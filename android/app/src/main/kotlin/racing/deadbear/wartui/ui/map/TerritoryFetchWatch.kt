package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.benchMs
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.platform.net.RxBytes
import kotlin.time.TimeMark
import kotlin.time.TimeSource

/**
 * The bench build's `fetching` line: how long the model's territory state spent in `FETCHING`, and
 * the bytes the app received over that span.
 *
 * The span runs from the state entering `FETCHING` to its leaving it. That holds the settle wait,
 * the plan and every region a view's chain fetches, so it is a view's time, not one region's: the
 * library's `fetched WDGWars territories` line times each region. The bytes are the whole app's,
 * as the system counts them per app, a basemap tile fetched meanwhile included: a view's bytes on
 * the wire. A bench that wants the territories alone uses the grid basemap, which requests nothing.
 */
class TerritoryFetchWatch(
    private val rx: RxBytes,
    private val log: BenchLog,
    private val clock: TimeSource = TimeSource.Monotonic,
) {
    private var fetching: Started? = null

    /** The model's territory state is now [state]. */
    fun on(state: TerritoryState) {
        val started = fetching
        if (state == TerritoryState.FETCHING) {
            if (started == null) fetching = Started(rx.received(), clock.markNow())
            return
        }
        if (started == null) return
        fetching = null
        val took = started.at.elapsedNow()
        val bytes = started.bytes?.let { before -> rx.received()?.let { it - before } }
        log.line { "fetching span_ms=${took.benchMs()} rx_bytes=${bytes ?: "na"} state_after=${state.name}" }
    }

    private class Started(
        val bytes: Long?,
        val at: TimeMark,
    )
}
