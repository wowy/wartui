package racing.deadbear.wartui.ui.map

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.EmptyWhy
import racing.deadbear.wartui.core.HeatStep
import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.TrailState

/**
 * What the Map tab draws: the trail for [epoch], and what a model of that epoch says of it.
 *
 * [title], [totalAps], [legend], [trail] and [pinned] come only from a model whose epoch is the
 * trail's, since the model and the trail arrive on separate streams: a model that moves first
 * must not title the previous capture's trail. [here] is the phone's, whatever the epoch.
 */
@Immutable
data class MapUiState(
    /** The trail's epoch, 0 before its first delta. */
    val epoch: UInt = 0u,
    val closed: List<DrawnSegment> = emptyList(),
    val open: DrawnSegment? = null,
    val here: Here? = null,
    /** Whether the camera stays on [here]. */
    val following: Boolean = false,
    /** The latest camera move, which a surface applies once. */
    val camera: CameraMove? = null,
    /** Null until the phone's preferences have loaded: no style is picked before then. */
    val basemap: Basemap? = null,
    /** `running`, or when the capture started. */
    val title: TextLine? = null,
    /** Null while no model of this epoch has arrived. */
    val totalAps: ULong? = null,
    val legend: List<HeatStep> = emptyList(),
    val trail: TrailState = TrailState.Loading,
    /** A capture picked on the Captures tab is shown, so LATEST returns to the default. */
    val pinned: Boolean = false,
) {
    /** No capture exists, so the map offers the Scan tab. */
    val offersScan: Boolean
        get() = trail == TrailState.Empty(EmptyWhy.NO_CAPTURE)
}
