package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.ui.kit.Heat
import kotlin.time.TimeMark

/**
 * What the Map tab asks of a map. MapLibre implements it; tests mock it.
 *
 * A ViewModel holds no `View`, and a map's view is destroyed when the tab is left, so the trail
 * lives in [MapViewModel] as plain state and [MapBinder] brings whatever surface exists up to it.
 */
interface MapSurface {
    /** The whole list of closed segments. A map's line source has no append. */
    fun setClosed(segments: List<DrawnSegment>)

    /** The stretch still being driven, which replaces the one drawn. */
    fun setOpen(segment: DrawnSegment?)

    /** The phone's position, with its accuracy ring. */
    fun setHere(here: Here?)

    fun moveCamera(to: CameraTarget)

    /**
     * Sets the camera to [view] at once, with no animation: the view the operator left, given to
     * a surface made on a return to the tab before any [moveCamera] newer than it.
     */
    fun restore(view: CameraView)

    /** Loads [basemap]'s style. The trail, "here" and the territories are drawn again once it has loaded. */
    fun setBasemap(basemap: Basemap)

    /** The WDGWars territories, which replace the ones drawn. */
    fun setTerritory(drawing: TerritoryDrawing)

    /** The selected cell's outline, which replaces the one drawn; null clears it. */
    fun setSelected(outline: SelectedOutline?)
}

/** A place, in degrees. */
data class LatLon(
    val lat: Double,
    val lon: Double,
)

/** A segment as the map draws it: its points, colored by its [heat]. */
data class DrawnSegment(
    val seq: UInt,
    val points: List<LatLon>,
    val heat: Heat,
)

/** Where the camera goes: a point, bounds to fit, or a bench's placement or zoom sweep. */
sealed interface CameraTarget {
    /** A point at [zoom], or at the zoom the camera holds when it is null. */
    data class Point(
        val at: LatLon,
        val zoom: Double? = null,
    ) : CameraTarget

    data class Bounds(
        val southWest: LatLon,
        val northEast: LatLon,
    ) : CameraTarget

    /**
     * A bench's placement: the camera is set to [at] and [zoom] at once. An ease would rest
     * wherever it was stopped, and a read there plans a fetch over a view nobody asked for. Only a
     * bench build's adb extras make one ([benchCamera]).
     */
    data class Jump(
        val at: LatLon,
        val zoom: Double,
    ) : CameraTarget

    /**
     * A bench's zoom sweep: the camera jumps to [from] when it is given, then zooms to [toZoom]
     * over [durationMs] about its center. Only a bench build's adb extras make one ([benchCamera]).
     */
    data class Sweep(
        val from: Jump?,
        val toZoom: Double,
        val durationMs: Int,
    ) : CameraTarget
}

/**
 * A camera move, applied once per [id]: a surface made after it was published applies the latest
 * one, and a state that repeats it moves nothing.
 */
data class CameraMove(
    val id: Long,
    val to: CameraTarget,
)

/**
 * The camera as it rests: [MapSurface]'s owner reports each rest, so a surface made after the tab
 * was left opens where the operator left it rather than at the world view. A restore uses only
 * [center] and [zoom]; [bounds] is what the territories are read for.
 */
data class CameraView(
    val center: LatLon,
    val zoom: Double,
    val bounds: ViewBounds,
)

/**
 * The box a view shows, in degrees. Across the antimeridian [west] lies east of [east], as the map
 * reports it there.
 */
data class ViewBounds(
    val south: Double,
    val west: Double,
    val north: Double,
    val east: Double,
)

/** A territory cell's edges, in degrees. */
data class CellBounds(
    val south: Double,
    val west: Double,
    val north: Double,
    val east: Double,
)

/**
 * The selected cell's edges and the zoom its outline starts at: the core's draw boundary, from the
 * model, so the outline does not follow a drawing emptied below that boundary, whose zoom is 0.
 */
data class SelectedOutline(
    val bounds: CellBounds,
    val fromZoom: Double,
)

/**
 * The WDGWars territories as GeoJSON text, made off the main thread: [cells], the core's polygon
 * per held record, and [grid], the gray grid's lines over the stored tiles. [drawZoom] and [mergeZoom] are
 * the core's boundaries, the zooms the fill and the outlines and grid start at. [closest] says the
 * cells were read in the closest band, one cell per record: only those are outlined. [rest] is when
 * the camera's rest this drawing answers came, null when a change to the overlay alone read it: a
 * bench build times the rendered frame from it, so no rest a drawing did not serve is timed.
 *
 * Two drawings are equal when their [id]s are: [MapUiState] is compared on every update and the
 * text can run to megabytes, so a comparison never reads it. A new drawing takes a new id.
 */
class TerritoryDrawing(
    val id: Long,
    val cells: String,
    val grid: String,
    val drawZoom: Double,
    val mergeZoom: Double,
    val closest: Boolean,
    val rest: TimeMark? = null,
) {
    /**
     * The zoom the cells' outlines start at. Runs read further out are outlined from no zoom the
     * map reaches: a pinch into the closest band would otherwise outline them whole until the
     * rest's read lands with one cell per record.
     */
    val outlineZoom: Double
        get() = if (closest) mergeZoom else NO_OUTLINE_ZOOM

    override fun equals(other: Any?): Boolean = other is TerritoryDrawing && other.id == id

    override fun hashCode(): Int = id.hashCode()

    // The text holds cells' places, which no log line shows.
    override fun toString(): String = "TerritoryDrawing(id=$id)"

    companion object {
        /** Nothing drawn: the overlay off, below the draw boundary, or refused past the cell cap. */
        val None =
            TerritoryDrawing(id = 0L, cells = GeoJson.EMPTY, grid = GeoJson.EMPTY, drawZoom = 0.0, mergeZoom = 0.0, closest = false)
    }
}

/** Past the deepest zoom MapLibre's camera reaches, 25.5: a layer that starts here never draws. */
const val NO_OUTLINE_ZOOM = 26.0

/** The most a fit zooms in: a short trail is shown at street scale, not down to the curb. */
const val FIT_ZOOM_MAX = 16.0

/** The zoom a point is shown at from the world view, and on a reset of the map. */
const val STREET_ZOOM = 15.0

/** Below this zoom the camera is still at the world view, so a point is shown at [STREET_ZOOM]. */
const val STREET_ZOOM_MIN = 10.0

/** The zoom a fit of bounds takes, given the zoom that would fill the view with them. */
fun fitZoom(zoom: Double): Double = minOf(zoom, FIT_ZOOM_MAX)

/** What the map draws under the trail. */
enum class Basemap {
    /** OpenFreeMap's streets, in the bundled dark style. */
    Streets,

    /** A graticule on a dark ground, which requests nothing. */
    Grid,
}
