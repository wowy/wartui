package racing.deadbear.wartui.source

import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.SourceTally
import kotlin.time.Duration

/** What the binding's feeds for the phone's two scanners share, as a pump uses one. */
interface SourceSink {
    fun report(state: SourceReport)

    /** Whether the running capture wants the scanner scanning. */
    fun scanning(): Boolean

    /** Waits until [scanning] differs from [was], and returns it. */
    suspend fun nextScanning(was: Boolean): Boolean
}

/** [SourceSink.scanning] now, and each change of it while collected. */
internal fun SourceSink.scanningChanges(): Flow<Boolean> =
    flow {
        var now = scanning()
        emit(now)
        while (true) {
            now = nextScanning(now)
            emit(now)
        }
    }

/** Report [state] now and [every] so often, until cancelled. */
internal suspend fun SourceSink.holdReporting(
    state: SourceReport,
    every: Duration,
): Nothing {
    while (true) {
        report(state)
        delay(every)
    }
}

/** What an empty push comes to. */
internal val NO_TALLY = SourceTally(0u, 0u, 0u, 0u)
