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

/** Where the camera goes: a point at the zoom it holds, or bounds to fit. */
sealed interface CameraTarget {
    data class Point(
        val at: LatLon,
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

/** What the map draws under the trail. */
enum class Basemap {
    /** OpenFreeMap's streets, in the bundled dark style. */
    Streets,

    /** A graticule on a dark ground, which requests nothing. */
    Grid,
}
