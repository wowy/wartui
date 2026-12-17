package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.benchMs
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.platform.net.RxBytes
import kotlin.time.TimeMark
import kotlin.time.TimeSource

/**
 * The bench build's count of what a territory fetch brought over the air: the bytes the app
 * received from the model's territory state going into `FETCHING` to its leaving it, and how
 * long that took.
 *
 * The count is the whole app's traffic, as the system keeps it per app: a basemap tile fetched
 * meanwhile is in it. A bench that wants the fetch alone uses the grid basemap, which requests
 * nothing.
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
        log.line { "fetch rx_bytes=${bytes ?: "na"} fetching_ms=${took.benchMs()} state_after=${state.name}" }
    }

    private class Started(
        val bytes: Long?,
        val at: TimeMark,
    )
}
