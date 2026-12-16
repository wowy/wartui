package racing.deadbear.wartui.ui.map

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.EmptyWhy
import racing.deadbear.wartui.core.HeatStep
import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.core.TerritoryBand
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.TrailState
import racing.deadbear.wartui.ui.NoTerritory
import racing.deadbear.wartui.ui.TerritoryLines

/**
 * What the Map tab draws: the trail for [epoch], and what a model of that epoch says of it.
 *
 * [title], [totalAps], [legend], [trail] and [pinned] come only from a model whose epoch is the
 * trail's, since the model and the trail arrive on separate streams: a model that moves first
 * must not title the previous capture's trail. [here] and [defaultLive] are the latest model's,
 * whatever the epoch.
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
    /** Where the camera last came to rest, which a fresh surface opens at. */
    val resting: Resting? = null,
    /** Null until the phone's preferences have loaded: no style is picked before then. */
    val basemap: Basemap? = null,
    /** `running`, or when the capture started. */
    val title: TextLine? = null,
    /** Null while no model of this epoch has arrived. */
    val totalAps: ULong? = null,
    val legend: List<HeatStep> = emptyList(),
    val trail: TrailState = TrailState.Loading,
    /** A capture picked on the Captures tab is shown, so a button returns to the default. */
    val pinned: Boolean = false,
    /**
     * The default capture is the running one, so the button that returns to it reads LIVE VIEW
     * rather than LATEST CAPTURE. It is the core's word for it, never derived from the stage.
     */
    val defaultLive: Boolean = false,
    /** The WDGWars territories switch, null until the phone's preferences have loaded. */
    val territoriesOn: Boolean? = null,
    /** What the layers sheet shows beside the switch, from the latest model. */
    val territory: TerritoryLines = NoTerritory,
    /** The layers sheet is up. */
    val layersOpen: Boolean = false,
    /** The WDGWars territories to draw, compared by id alone. */
    val territoryDrawing: TerritoryDrawing = TerritoryDrawing.None,
    /** The territory cell the operator tapped, outlined on the map and named in a box over it. */
    val selected: SelectedCellBox? = null,
    /** The bench build's zoom readout, null in any other build and before the camera's first rest. */
    val zoomReadout: ZoomReadout? = null,
) {
    /** No capture exists, so the map offers the Scan tab. */
    val offersScan: Boolean
        get() = trail == TrailState.Empty(EmptyWhy.NO_CAPTURE)
}

/**
 * The cell the operator tapped, as the core gives it: Kotlin decides neither which cell a tap names
 * nor when it clears. The box's text is the core's words, [countLine] included.
 */
data class SelectedCellBox(
    val outline: SelectedOutline,
    val gang: String,
    val countLine: String,
)

/**
 * The camera's latest rest, and the id of the latest [CameraMove] published when it arrived, 0 for
 * none. A fresh surface restores [view] and then applies only a move newer than [afterMove]: an
 * older one is already part of the view, and applying it again would undo the operator's pan and
 * zoom since.
 */
data class Resting(
    val view: CameraView,
    val afterMove: Long,
)

/**
 * The bench build's readout of the camera's last rest: its [zoom], the territory [band] the model's
 * boundaries put it in, and whether a tap there selects a cell. It moves on a rest and on a change
 * to the boundaries, never per frame of a gesture: a recomposition each frame would skew the frame
 * times the bench measures.
 */
data class ZoomReadout(
    val zoom: Double,
    val band: TerritoryBand,
    val taps: Boolean,
)
