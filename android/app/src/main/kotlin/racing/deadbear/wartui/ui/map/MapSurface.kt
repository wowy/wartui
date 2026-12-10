package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.ui.kit.Heat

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

    /** Loads [basemap]'s style. The trail and "here" are drawn again once it has loaded. */
    fun setBasemap(basemap: Basemap)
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

/** Where the camera goes: a point, or bounds to fit. */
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
 * was left opens where the operator left it rather than at the world view.
 */
data class CameraView(
    val center: LatLon,
    val zoom: Double,
)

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
