package racing.deadbear.wartui.source

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.core.CellResult
import racing.deadbear.wartui.core.CellTech
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.SourceTally
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState
import java.util.Locale
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/**
 * How often the pump asks and reports. [reportEvery] is half the binding's
 * `sourceReportEveryMs()`, so a report late by a scheduler's slack still lands inside it.
 */
data class CellPacing(
    val reportEvery: Duration,
    /** From one request's start to the next's. Android refreshes its cells no faster than this. */
    val askEvery: Duration = 2.seconds,
    /** A request unanswered this long is given up, and the next one made. */
    val timeout: Duration = 5.seconds,
    /** This long with no answer, the source reads waiting. */
    val waitingAfter: Duration = 10.seconds,
)

/**
 * Feeds the cell towers the phone hears to the app core while a capture wants them, and tells it
 * what the radio is doing.
 *
 * It is built only on a phone with a cellular radio: without one the core has no cell source.
 *
 * It asks only while the [sink] reads scanning, which a capture started with `phone cell` on holds.
 * It never asks for a permission: Start asks for location, which is what lets Android give an app
 * the cells.
 *
 * **Pace.** One request at a time, one started every [CellPacing.askEvery]. One that takes longer
 * is followed at once by the next.
 *
 * **What is pushed.** Android answers with cells it gave before while the modem has no newer ones,
 * so a cell is pushed once per stamp, and never one stamped before scanning started: that one was
 * heard before the capture wanted it. The cells remembered are the last non-empty answer's alone,
 * so the memory is bounded by the answer and does not grow with the capture. A result already older
 * than the feed's limit is pushed all the same, and so is a cell with no full identity: the feed
 * refuses and counts both.
 *
 * **State.** Each change is reported at once, and the state again every
 * [CellPacing.reportEvery], or the runtime takes the source as silent. It reads running from the
 * start, and waiting once [CellPacing.waitingAfter] has gone with every request failed or
 * unanswered, so one failure is not a state. An answer with no cells is an answer.
 *
 * [bench] carries counts, technologies and milliseconds alone: never a cell's identity, an
 * operator's name or a place.
 */
class CellPump(
    private val scanner: CellScanner,
    private val sink: CellSink,
    private val permissions: StateFlow<PermissionState>,
    private val wallNow: () -> Long,
    private val elapsedNowMs: () -> Long,
    private val bench: BenchLog,
    private val pacing: CellPacing,
    scope: CoroutineScope,
) {
    /** The pump's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            sink.scanningChanges().distinctUntilChanged().collectLatest { scanning ->
                if (scanning) run() else sink.report(SourceReport.OFF)
            }
        }

    /** Ask while a capture wants it, until cancelled. */
    private suspend fun run() {
        val since = elapsedNowMs()
        // Held across stretches, so airplane mode on and off again pushes no result twice.
        val pushed = PushedCells()
        val granted = permissions.map { it.location == Grant.Granted }.distinctUntilChanged()
        val radioOn = scanner.airplaneMode().map { !it }
        combine(granted, scanner.locationEnabled(), radioOn, ::gateOf)
            .distinctUntilChanged()
            .collectLatest { gate ->
                when (gate) {
                    Gate.Refused -> sink.holdReporting(SourceReport.REFUSED, pacing.reportEvery)
                    Gate.RadioOff -> sink.holdReporting(SourceReport.RADIO_OFF, pacing.reportEvery)
                    Gate.Open -> Asking(since, pushed).run()
                }
            }
    }

    /** One stretch of requests, while nothing stands in the way. */
    private inner class Asking(
        /** When scanning started: a result stamped before it is never pushed. */
        private val since: Long,
        private val pushed: PushedCells,
    ) {
        private val state = MutableStateFlow(SourceReport.RUNNING)

        /** How many requests were answered. Each one starts the wait for the next again. */
        private val answers = MutableStateFlow(0L)

        /** When the last answer with a new stamp came, or null before the first. */
        private var lastNew: Long? = null

        suspend fun run(): Unit =
            coroutineScope {
                launch { state.collectLatest { sink.holdReporting(it, pacing.reportEvery) } }
                launch {
                    answers.collectLatest {
                        state.value = SourceReport.RUNNING
                        delay(pacing.waitingAfter)
                        state.value = SourceReport.WAITING
                    }
                }
                ask()
            }

        private suspend fun ask(): Nothing {
            while (true) {
                val asked = elapsedNowMs()
                val answer = withTimeoutOrNull(pacing.timeout) { scanner.request() }
                val now = elapsedNowMs()
                when (answer) {
                    is CellAnswer.Heard -> taken(answer.cells, asked, now)
                    is CellAnswer.Failed -> bench.line { failureLine(answer.why.key, now - asked, now) }
                    null -> bench.line { failureLine(UNANSWERED, null, now) }
                }
                delay(pacing.askEvery - (elapsedNowMs() - asked).milliseconds)
            }
        }

        /** One answer: push what is new. */
        private fun taken(
            cells: List<PlatformCell>,
            asked: Long,
            now: Long,
        ) {
            answers.update { it + 1 }
            val fresh = cells.filter { it.timestampMs >= since && !pushed.holds(it) }
            // An empty answer keeps the last one's stamps, or the next would push Android's cache again.
            if (cells.isNotEmpty()) pushed.set(cells)
            val wall = wallNow()
            val tally = if (fresh.isEmpty()) NO_TALLY else sink.push(fresh.map { it.toResult(wall, now) })
            val before = lastNew
            if (fresh.isNotEmpty()) lastNew = now
            bench.line { answerLine(cells, fresh, now - asked, before?.let { now - it }, now, tally) }
        }

        private fun failureLine(
            why: String,
            tookMs: Long?,
            now: Long,
        ): String = "cell answer_ms=${ms(tookMs?.toDouble())} result=$why gap_ms=${ms(lastNew?.let { (now - it).toDouble() })}"

        private fun answerLine(
            cells: List<PlatformCell>,
            fresh: List<PlatformCell>,
            tookMs: Long,
            gapMs: Long?,
            now: Long,
            tally: SourceTally,
        ): String {
            val ages = fresh.map { (now - it.timestampMs).toDouble() }.sorted()
            return buildString {
                append("cell answer_ms=${ms(tookMs.toDouble())} result=ok gap_ms=${ms(gapMs?.toDouble())}")
                append(" cells=${cells.size} new=${fresh.size}")
                append(" age_min=${ms(ages.firstOrNull())} age_p50=${ms(ages.quantile(0.5))}")
                append(" age_p95=${ms(ages.quantile(0.95))} age_max=${ms(ages.lastOrNull())}")
                CellTech.entries.forEach { tech ->
                    val (registered, neighbors) = cells.filter { it.tech == tech }.partition { it.registered }
                    val key = tech.name.lowercase(Locale.ROOT)
                    append(" ${key}_reg=${registered.size} ${key}_reg_full=${registered.count { it.fullyIdentified }}")
                    append(" ${key}_nbr=${neighbors.size} ${key}_nbr_full=${neighbors.count { it.fullyIdentified }}")
                }
                append(" taken=${tally.taken} stale=${tally.stale} invalid=${tally.invalid}")
            }
        }
    }
}

/** The last non-empty answer's cells, each by its identity and stamp, while scanning is wanted. */
private class PushedCells {
    private var last: List<PlatformCell> = emptyList()

    /** A scan of the list: a modem reports a few dozen cells at most. */
    fun holds(cell: PlatformCell): Boolean = last.any(cell::sameHearing)

    fun set(cells: List<PlatformCell>) {
        last = cells
    }
}

/**
 * The binding's result from the platform's. Android stamps a cell on the monotonic clock, so its
 * time is the wall clock now less its age there. Never log one: its generated text prints the
 * cell's identity.
 */
internal fun PlatformCell.toResult(
    wallNowMs: Long,
    elapsedNowMs: Long,
): CellResult =
    CellResult(
        tech = tech,
        mcc = mcc,
        mnc = mnc,
        area = area,
        cellId = cellId,
        arfcn = channel?.toUInt(),
        operator = operator,
        dbm = dbm,
        heardAtMs = wallNowMs - (elapsedNowMs - timestampMs),
    )

/** A bench line's word for a request given up after [CellPacing.timeout]. */
private const val UNANSWERED = "unanswered"
