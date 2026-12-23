package racing.deadbear.wartui.source

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.ReceiveChannel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.produceIn
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.core.BluetoothResult
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.SourceTally
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState
import kotlin.time.Duration
import kotlin.time.Duration.Companion.microseconds
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds

/**
 * How the pump scans, pushes and reports. [reportEvery] is half the binding's
 * `sourceReportEveryMs()`, so a report late by a scheduler's slack still lands inside it.
 */
data class BluetoothPacing(
    val reportEvery: Duration,
    val mode: BluetoothScanMode = BluetoothScanMode.Balanced,
    /** Android demotes a scan that runs past its timeout, 5 minutes on some phones, to low power. */
    val restartEvery: Duration = 4.minutes,
    /**
     * The shortest gap between two starts. Android lets an app start 5 scans in 30 s, and the
     * link's own search for the device takes up to 4 of them.
     */
    val startsApart: Duration = 30.seconds,
    /**
     * How long the phone may hear nothing and still read running, within one scan or across a
     * planned restart. The engine gives the nodes Bluetooth back after 60 s of waiting.
     */
    val quietLimit: Duration = 30.seconds,
    /** A busy room sends over a hundred results a second, and each push crosses the binding. */
    val pushEvery: Duration = 250.milliseconds,
    val benchEvery: Duration = 10.seconds,
)

/**
 * Feeds the advertisements the phone's Bluetooth hears to the app core while a capture wants
 * them, and tells it what the scanner is doing.
 *
 * It scans only while the [sink] reads scanning, which a capture started with Bluetooth and
 * `phone Bluetooth` on holds. It never asks for a permission: Start does.
 *
 * **State.** Running takes Bluetooth from the nodes, so it is reported only once a scan has heard
 * something. Without precise location or location services Android starts a scan that hears
 * nothing, and says nothing of it. Until a first result the source reads waiting, as it does
 * while a start is held back. Android can also stop giving a scan results without ending it, so
 * the source reads waiting again once nothing has been heard for [BluetoothPacing.quietLimit], and
 * running at the next advertisement. The planned restart stays running through its gap. Each
 * change is reported at once, and the state again every [BluetoothPacing.reportEvery], or the
 * runtime takes the source as silent.
 *
 * **Starts.** The last start is the pump's, not a capture's, so [BluetoothPacing.startsApart]
 * holds from one capture to the next and across Bluetooth switched off and on.
 *
 * **What is pushed.** Every advertisement but a bonded device's, which counts as heard: the scan
 * works, and the device is the operator's own. The bonded devices are read again for each batch, so
 * one paired during a scan is left out from the next batch on. While they cannot be read, nothing
 * is pushed and nothing counts as heard, so the nodes take Bluetooth back. The engine deduplicates
 * the rest.
 *
 * [bench] carries counts and milliseconds alone: never an address, a name or a place.
 */
class BluetoothPump(
    private val scanner: BluetoothScanner,
    private val sink: BluetoothSink,
    private val permissions: StateFlow<PermissionState>,
    private val wallNow: () -> Long,
    private val elapsedNowMicros: () -> Long,
    private val bench: BenchLog,
    private val pacing: BluetoothPacing,
    scope: CoroutineScope,
) {
    /**
     * When the last scan started, or null before the first. One stretch of scanning ends before
     * the next begins, so nothing else reads or writes it.
     */
    private var lastStart: Long? = null

    /** The pump's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            sink.scanningChanges().distinctUntilChanged().collectLatest { scanning ->
                if (scanning) run() else sink.report(SourceReport.OFF)
            }
        }

    /** Scan while a capture wants it, until cancelled. */
    private suspend fun run() {
        if (!scanner.hasBluetooth) sink.holdReporting(SourceReport.ABSENT, pacing.reportEvery)
        val granted =
            permissions
                .map { it.bluetooth == Grant.Granted && it.location == Grant.Granted }
                .distinctUntilChanged()
        combine(granted, scanner.locationEnabled(), scanner.bluetoothOn(), ::gateOf)
            .distinctUntilChanged()
            .collectLatest { gate ->
                when (gate) {
                    Gate.Refused -> sink.holdReporting(SourceReport.REFUSED, pacing.reportEvery)
                    Gate.RadioOff -> sink.holdReporting(SourceReport.RADIO_OFF, pacing.reportEvery)
                    Gate.Open -> Scanning().run()
                }
            }
    }

    /** One stretch of scanning, while nothing stands in the way: one scan after another. */
    private inner class Scanning {
        private val state = MutableStateFlow(SourceReport.WAITING)

        private var window = Window(elapsedNowMicros(), scanner.dropped())

        /** When an advertisement was last heard, in this scan or one before it. */
        private var lastHeard = elapsedNowMicros()

        suspend fun run(): Unit =
            coroutineScope {
                launch { state.collectLatest { sink.holdReporting(it, pacing.reportEvery) } }
                while (true) {
                    holdStart()
                    when (scan()) {
                        ScanEnd.Due -> {}

                        ScanEnd.TooOften -> {
                            state.value = SourceReport.WAITING
                        }

                        ScanEnd.Failed -> {
                            state.value = SourceReport.RADIO_OFF
                        }
                    }
                }
            }

        /** Wait until another scan may start. */
        private suspend fun holdStart() {
            val last = lastStart ?: return
            delay((last - elapsedNowMicros()).microseconds + pacing.startsApart)
        }

        /** One scan, from its start until it is due a restart or fails. */
        private suspend fun scan(): ScanEnd =
            coroutineScope {
                val started = elapsedNowMicros()
                lastStart = started
                window.starts++
                if (state.value != SourceReport.RUNNING) state.value = SourceReport.WAITING
                // The scan's own bounded buffer, read here alone. This scope ends only once the
                // scan has stopped, so the next never starts beside it.
                val events = scanner.scan(pacing.mode).produceIn(this)
                var end: ScanEnd? = null
                try {
                    while (end == null) {
                        delay(pacing.pushEvery)
                        val batch = drain(events)
                        val heard = batch.adverts.isNotEmpty() && taken(batch.adverts)
                        val now = elapsedNowMicros()
                        if (heard) {
                            lastHeard = now
                            state.value = SourceReport.RUNNING
                        } else if ((now - lastHeard).microseconds >= pacing.quietLimit) {
                            state.value = SourceReport.WAITING
                        }
                        benchWhenDue()
                        val ran = (now - started).microseconds
                        end = batch.end ?: ScanEnd.Due.takeIf { ran >= pacing.restartEvery }
                    }
                } finally {
                    events.cancel()
                }
                end
            }

        /** Push all but the bonded devices. False, with nothing pushed, when those cannot be read. */
        private fun taken(adverts: List<PlatformAdvert>): Boolean {
            val bonded = scanner.bonded()
            val now = elapsedNowMicros()
            if (bonded == null) {
                window.add(adverts, pushed = 0, bonded = 0, NO_TALLY, now)
                return false
            }
            val wall = wallNow()
            val others = adverts.filterNot { it.address.uppercase() in bonded }
            val tally = if (others.isEmpty()) NO_TALLY else sink.push(others.map { it.toResult(wall, now) })
            window.add(adverts, pushed = others.size, bonded = adverts.size - others.size, tally, now)
            return true
        }

        private fun benchWhenDue() {
            val now = elapsedNowMicros()
            if ((now - window.since).microseconds < pacing.benchEvery) return
            val dropped = scanner.dropped()
            val done = window
            bench.line { done.line(now, dropped, pacing.mode) }
            window = Window(now, dropped)
        }
    }
}

/** Why one scan ended. */
private enum class ScanEnd {
    /** It ran its time, and another follows. */
    Due,

    /** Android refused it as one start too many. */
    TooOften,

    /** It did not start, or ended, for any other reason. */
    Failed,
}

/** What was waiting in a scan's buffer, and how the scan ended when it did. */
private class Batch(
    val adverts: List<PlatformAdvert>,
    val end: ScanEnd?,
)

private fun drain(events: ReceiveChannel<BluetoothScanEvent>): Batch {
    val adverts = mutableListOf<PlatformAdvert>()
    while (true) {
        val next = events.tryReceive()
        if (next.isClosed) return Batch(adverts, ScanEnd.Failed)
        when (val event = next.getOrNull()) {
            null -> return Batch(adverts, end = null)
            is BluetoothScanEvent.Heard -> adverts += event.advert
            is BluetoothScanEvent.Failed -> return Batch(adverts, if (event.tooOften) ScanEnd.TooOften else ScanEnd.Failed)
        }
    }
}

/**
 * What one bench line covers, from [since]. It holds addresses only to count them, and the next
 * line starts another. Its results are the pushed, the bonded, and those left out because the
 * bonded devices could not be read.
 */
private class Window(
    val since: Long,
    private val droppedBefore: Long,
) {
    var starts = 0

    private val advertisers = HashSet<String>()
    private val agesMs = ArrayList<Double>()
    private var pushed = 0
    private var bonded = 0
    private var tally = NO_TALLY

    fun add(
        adverts: List<PlatformAdvert>,
        pushed: Int,
        bonded: Int,
        of: SourceTally,
        now: Long,
    ) {
        adverts.forEach {
            advertisers += it.address
            agesMs += (now - it.timestampMicros) / MICROS_PER_MS.toDouble()
        }
        this.pushed += pushed
        this.bonded += bonded
        tally =
            SourceTally(
                taken = tally.taken + of.taken,
                stale = tally.stale + of.stale,
                full = tally.full + of.full,
                invalid = tally.invalid + of.invalid,
            )
    }

    fun line(
        now: Long,
        dropped: Long,
        mode: BluetoothScanMode,
    ): String {
        val ages = agesMs.sorted()
        return "bt span_ms=${(now - since) / MICROS_PER_MS} results=${ages.size} advertisers=${advertisers.size}" +
            " age_p50=${ms(ages.quantile(0.5))} age_p95=${ms(ages.quantile(0.95))} age_max=${ms(ages.lastOrNull())}" +
            " pushed=$pushed taken=${tally.taken} stale=${tally.stale} full=${tally.full} invalid=${tally.invalid}" +
            " bonded=$bonded dropped=${dropped - droppedBefore} starts=$starts mode=${mode.key}"
    }
}

/**
 * The binding's result from the platform's. Android stamps a result on the monotonic clock, so
 * its time is the wall clock now less its age there.
 */
internal fun PlatformAdvert.toResult(
    wallNowMs: Long,
    elapsedNowMicros: Long,
): BluetoothResult =
    BluetoothResult(
        address = address,
        name = name,
        mfgrId = companyId,
        rssi = rssi,
        heardAtMs = wallNowMs - (elapsedNowMicros - timestampMicros) / MICROS_PER_MS,
    )
