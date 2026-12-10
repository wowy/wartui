package racing.deadbear.wartui.ui.map

import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.pow

// With streets off the map draws a graticule in their place, which needs no network: lines
// generated for the view each time the camera comes to rest, spaced by `gridStepDegrees`.

/** Spacings a graticule takes, in degrees, finest first: each reads as a round number. */
private val STEPS =
    listOf(0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0)

/** Degrees a screen spans at zoom 0 over the lines wanted across it: about six. */
private const val SPAN_OVER_LINES = 360.0 * 4 / 6

/** Past this many lines a view is drawn with fewer, so a stale zoom cannot ask for thousands. */
private const val MAX_LINES = 200

private const val MAX_LAT = 85.0

private const val FULL_TURN = 360.0

/** The graticule's spacing at [zoom]: about six lines across a phone's screen, wider as the map zooms out. */
fun gridStepDegrees(zoom: Double): Double {
    val wanted = SPAN_OVER_LINES / 2.0.pow(zoom)
    return STEPS.firstOrNull { it >= wanted } ?: STEPS.last()
}

/** The graticule over the view from [southWest] to [northEast] at [zoom], as GeoJSON lines. */
internal fun graticule(
    southWest: LatLon,
    northEast: LatLon,
    zoom: Double,
): String = GeoJson.lines(graticuleLines(southWest, northEast, zoom))

/**
 * The graticule's lines, each a pair of ends. A view across the antimeridian comes with its west
 * edge east of its east edge, so the east edge is unwrapped past 180: a map draws a longitude
 * beyond ±180 on the next world, so one range draws continuously where two would meet at a seam.
 * A view zoomed out past one world is held to 360 degrees, which bounds the lines it asks for.
 */
internal fun graticuleLines(
    southWest: LatLon,
    northEast: LatLon,
    zoom: Double,
): List<List<LatLon>> {
    val viewWest = southWest.lon
    val unwrapped = if (northEast.lon < viewWest) northEast.lon + FULL_TURN else northEast.lon
    val viewEast = unwrapped.coerceAtMost(viewWest + FULL_TURN)
    var step = gridStepDegrees(zoom)
    while ((northEast.lat - southWest.lat) / step + (viewEast - viewWest) / step > MAX_LINES && step < STEPS.last()) {
        step = STEPS.first { it > step }
    }
    // One step past the view on every side, so a small pan shows no edge before the next rest.
    val south = (floor(southWest.lat / step) * step - step).coerceAtLeast(-MAX_LAT)
    val north = (ceil(northEast.lat / step) * step + step).coerceAtMost(MAX_LAT)
    val west = floor(viewWest / step) * step - step
    val east = ceil(viewEast / step) * step + step
    val meridians =
        generateSequence(west) { it + step }
            .takeWhile { it <= east }
            .map { lon -> listOf(LatLon(south, lon), LatLon(north, lon)) }
    val parallels =
        generateSequence(floor(south / step) * step) { it + step }
            .takeWhile { it <= north }
            .filter { it >= south }
            .map { lat -> listOf(LatLon(lat, west), LatLon(lat, east)) }
    return (meridians + parallels).take(MAX_LINES * 2).toList()
}
