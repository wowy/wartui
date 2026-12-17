package racing.deadbear.wartui.source

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.benchMs
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.WifiResult
import racing.deadbear.wartui.core.WifiTally
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState
import kotlin.time.Duration
import kotlin.time.Duration.Companion.microseconds
import kotlin.time.Duration.Companion.seconds

/**
 * How often the pump scans and reports. [reportEvery] is half the binding's
 * `sourceReportEveryMs()`, so a report late by a scheduler's slack still lands inside it.
 */
data class WifiPacing(
    val reportEvery: Duration,
    /** One scan every 32 s keeps four inside any 2 minutes, Android's throttle. */
    val throttledEvery: Duration = 32.seconds,
    /** The shortest gap between two scans with the throttle off. */
    val floor: Duration = 2.seconds,
    /** With the throttle off, the next scan starts this long after the last if no results came. */
    val timeout: Duration = 10.seconds,
)

/**
 * Feeds the phone's Wi-Fi scan results to the app core while a capture wants them, and tells it
 * what the scanner is doing.
 *
 * It scans only while the [sink] reads scanning, which a capture started with `phone Wi-Fi` on
 * holds. It never asks for a permission: Start asks for location, which is what lets Android hand
 * an app scan results.
 *
 * **Pace.** With Android's throttle on, read again before each scan, it starts one every
 * [WifiPacing.throttledEvery], so none is refused. With it off, the next starts as the last one's
 * results arrive, no sooner than [WifiPacing.floor] after it. Every results broadcast is taken,
 * the system's and other apps' scans included: they cost this app nothing.
 *
 * **What is pushed.** Android hands back its whole cache at each broadcast, earlier scans
 * included, so a result is pushed once per stamp, and never one stamped before scanning started:
 * that one was heard before the capture wanted it. The stamps remembered are the last non-empty
 * list's alone, so the memory is bounded by the list and does not grow with the capture. A result
 * already older than the feed's limit is pushed all the same: the feed refuses and counts it,
 * which is what the Scan tab and the bench read.
 *
 * **State.** Each change is reported at once, and the state again every
 * [WifiPacing.reportEvery], or the runtime takes the source as silent. A scan refused with no
 * results for longer than one pace reads waiting, so a scan Android holds back once is not.
 *
 * [bench] carries counts and milliseconds alone: never a BSSID, an SSID or a place.
 */
class WifiPump(
    private val scanner: WifiScanner,
    private val sink: WifiSink,
    private val permissions: StateFlow<PermissionState>,
    private val wallNow: () -> Long,
    private val elapsedNowMicros: () -> Long,
    private val bench: BenchLog,
    private val pacing: WifiPacing,
    scope: CoroutineScope,
) {
    /** The pump's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            scanningChanges().distinctUntilChanged().collectLatest { scanning ->
                if (scanning) run() else sink.report(SourceReport.OFF)
            }
        }

    private fun scanningChanges(): Flow<Boolean> =
        flow {
            var now = sink.scanning()
            emit(now)
            while (true) {
                now = sink.nextScanning(now)
                emit(now)
            }
        }

    /** Scan while a capture wants it, until cancelled. */
    private suspend fun run() {
        if (!scanner.hasWifi) holdReporting(SourceReport.ABSENT)
        val since = elapsedNowMicros()
        // Held across stretches, so location switched off and on again pushes no result twice.
        val pushed = Pushed()
        val granted = permissions.map { it.location == Grant.Granted }.distinctUntilChanged()
        combine(granted, scanner.locationEnabled(), scanner.scanAvailable(), ::gateOf)
            .distinctUntilChanged()
            .collectLatest { gate ->
                when (gate) {
                    Gate.Refused -> holdReporting(SourceReport.REFUSED)
                    Gate.RadioOff -> holdReporting(SourceReport.RADIO_OFF)
                    Gate.Open -> Scanning(since, pushed).run()
                }
            }
    }

    /** Report [state] now and every [WifiPacing.reportEvery], until cancelled. */
    private suspend fun holdReporting(state: SourceReport): Nothing {
        while (true) {
            sink.report(state)
            delay(pacing.reportEvery)
        }
    }

    /**
     * One stretch of scanning, while nothing stands in the way. Its state is its loop's alone:
     * the broadcasts reach that loop through a channel, so the scope's dispatcher may run its
     * coroutines on any threads.
     */
    private inner class Scanning(
        /** When scanning started: a result stamped before it is never pushed. */
        private val since: Long,
        private val pushed: Pushed,
    ) {
        private val state = MutableStateFlow(SourceReport.RUNNING)

        /**
         * Each broadcast's updated flag. A broadcast dropped from a full buffer loses no result,
         * since the next one reads Android's whole cache.
         */
        private val broadcasts = Channel<Boolean>(BROADCASTS_HELD, BufferOverflow.DROP_OLDEST)

        /** When the last updated results arrived, or scanning started. */
        private var lastFresh = elapsedNowMicros()

        /** A scan was refused since [lastFresh]. */
        private var refused = false

        /** The pump's own scan is outstanding. */
        private var own = false

        private var throttled = false

        suspend fun run(): Unit =
            coroutineScope {
                launch { state.collectLatest { holdReporting(it) } }
                launch { scanner.scanDone().collect { broadcasts.send(it) } }
                pace()
            }

        private suspend fun pace(): Nothing {
            var lastStart = elapsedNowMicros()
            var nextStart = lastStart
            while (true) {
                val now = elapsedNowMicros()
                if (now >= nextStart) {
                    throttled = scanner.throttled()
                    own = scanner.startScan()
                    if (!own) refused = true
                    lastStart = now
                    nextStart = now + (if (throttled) pacing.throttledEvery else pacing.timeout).inWholeMicroseconds
                } else {
                    val updated = withTimeoutOrNull((nextStart - now).microseconds) { broadcasts.receive() }
                    if (updated != null) {
                        taken(updated)
                        if (!throttled) nextStart = maxOf(lastStart + pacing.floor.inWholeMicroseconds, elapsedNowMicros())
                    }
                }
                judge()
            }
        }

        /** One results broadcast: push what is new, whether or not the results were updated. */
        private fun taken(updated: Boolean) {
            val now = elapsedNowMicros()
            val wall = wallNow()
            val results = scanner.results()
            val fresh = results.filter { it.timestampMicros >= since && (it.bssid to it.timestampMicros) !in pushed.stamps }
            // An empty read, a refusal or Android briefly holding nothing, keeps the stamps: the
            // next read would push Android's whole cache again, too old for the feed by then.
            if (results.isNotEmpty()) pushed.stamps = results.mapTo(HashSet(results.size)) { it.bssid to it.timestampMicros }
            val tally = if (fresh.isEmpty()) NO_TALLY else sink.push(fresh.map { it.toResult(wall, now) })
            val wasOwn = own
            own = false
            if (updated) {
                lastFresh = now
                refused = false
            } else {
                refused = true
            }
            bench.line { benchLine(updated, wasOwn, results.size, fresh, now, tally) }
        }

        /** Waiting once a refusal has gone a whole pace without updated results. */
        private fun judge() {
            val pace = if (throttled) pacing.throttledEvery else pacing.timeout
            val held = refused && elapsedNowMicros() - lastFresh >= pace.inWholeMicroseconds
            state.value = if (held) SourceReport.WAITING else SourceReport.RUNNING
        }

        private fun benchLine(
            updated: Boolean,
            wasOwn: Boolean,
            results: Int,
            fresh: List<PlatformScan>,
            now: Long,
            tally: WifiTally,
        ): String {
            val ages = fresh.map { (now - it.timestampMicros) / MICROS_PER_MS.toDouble() to bandOf(it.frequencyMhz) }
            val all = ages.map { it.first }.sorted()
            val byBand = Band.entries.associateWith { band -> ages.filter { it.second == band }.map { it.first }.sorted() }
            return buildString {
                append("wifi updated=${flag(updated)} own=${flag(wasOwn)} results=$results new=${fresh.size}")
                append(" age_min=${ms(all.firstOrNull())} age_p50=${ms(all.quantile(0.5))}")
                append(" age_p95=${ms(all.quantile(0.95))} age_max=${ms(all.lastOrNull())}")
                Band.entries.forEach { append(" ${it.key}=${byBand.getValue(it).size}") }
                Band.entries.forEach { append(" ${it.key}_p95=${ms(byBand.getValue(it).quantile(0.95))}") }
                append(" throttled=${flag(throttled)} taken=${tally.taken} stale=${tally.stale} invalid=${tally.invalid}")
            }
        }
    }
}

/** The last broadcast's results, each by its address and stamp, while scanning is wanted. */
private class Pushed {
    var stamps: Set<Pair<String, Long>> = emptySet()
}

/** What stands between the pump and a scan. */
private enum class Gate { Refused, RadioOff, Open }

private fun gateOf(
    granted: Boolean,
    locationOn: Boolean,
    scanAvailable: Boolean,
): Gate =
    when {
        !granted -> Gate.Refused
        !locationOn || !scanAvailable -> Gate.RadioOff
        else -> Gate.Open
    }

/**
 * The binding's result from the platform's. Android stamps a result on the monotonic clock, so
 * its time is the wall clock now less its age there.
 */
internal fun PlatformScan.toResult(
    wallNowMs: Long,
    elapsedNowMicros: Long,
): WifiResult =
    WifiResult(
        bssid = bssid,
        ssid = ssidBytes,
        security = securityOf(capabilities),
        freqMhz = frequencyMhz.toUInt(),
        rssi = level,
        heardAtMs = wallNowMs - (elapsedNowMicros - timestampMicros) / MICROS_PER_MS,
        rcoi = rcoi,
    )

/** A band, read from the frequency as `docs/sources.md` § "In the export" reads one. */
private enum class Band(
    val key: String,
) {
    G24("g24"),
    G5("g5"),
    G6("g6"),
}

private fun bandOf(mhz: Int): Band? =
    when (mhz) {
        in 2400..2500 -> Band.G24
        in 4900..5900 -> Band.G5
        in 5925..7125 -> Band.G6
        else -> null
    }

/** The value at [q] of a sorted list, its rank rounded down; null when empty. */
private fun List<Double>.quantile(q: Double): Double? = if (isEmpty()) null else this[((size - 1) * q).toInt()]

private fun ms(value: Double?): String = value?.let(::benchMs) ?: "-"

private fun flag(on: Boolean): String = if (on) "1" else "0"

private val NO_TALLY = WifiTally(0u, 0u, 0u, 0u)

private const val MICROS_PER_MS = 1_000L

private const val BROADCASTS_HELD = 8
