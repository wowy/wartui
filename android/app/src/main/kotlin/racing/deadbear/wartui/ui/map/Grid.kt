package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.core.GridStep
import racing.deadbear.wartui.core.StoredTile
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.pow
import kotlin.math.roundToLong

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

/**
 * The WDGWars territories' gray grid over the stored [tiles]: one line per grid row and one per
 * grid column, [step] apart, each clipped to the tiles it crosses. Unheld cells are not in the
 * data, so the grid outlines them at their true edges in N + M lines rather than a polygon each.
 *
 * A tile not stored gets no line inside it: there the phone does not know which cells are unheld.
 * Where stored tiles abut, a row's or a column's pieces join into one line. Lines are keyed by
 * their whole grid index, so an edge two tiles share is drawn once: a line drawn twice draws
 * darker. A column on the antimeridian is keyed at -180 whichever side's tile it comes from, so
 * the map's world copies draw it once too. Tiles are whole degrees in the core's wrapped frame, so
 * no line crosses the antimeridian.
 */
internal fun territoryGridLines(
    tiles: List<StoredTile>,
    step: GridStep,
): List<List<LatLon>> {
    if (tiles.isEmpty() || !(step.lat > 0.0) || !(step.lng > 0.0)) return emptyList()
    val world = (FULL_TURN / step.lng).roundToLong()
    // Each row's longitudes and each column's latitudes, in whole degrees, by grid index.
    val rows = HashMap<Long, MutableList<Span>>()
    val columns = HashMap<Long, MutableList<Span>>()
    for (tile in tiles) {
        for (row in firstIndex(tile.south, step.lat)..lastIndex(tile.south + 1, step.lat)) {
            rows.getOrPut(row) { mutableListOf() } += Span(tile.west, tile.west + 1)
        }
        for (column in firstIndex(tile.west, step.lng)..lastIndex(tile.west + 1, step.lng)) {
            columns.getOrPut(onOneWorld(column, world)) { mutableListOf() } += Span(tile.south, tile.south + 1)
        }
    }
    val parallels =
        rows.keys.sorted().flatMap { row ->
            val lat = row * step.lat
            joined(rows.getValue(row)).map { listOf(LatLon(lat, it.from.toDouble()), LatLon(lat, it.to.toDouble())) }
        }
    val meridians =
        columns.keys.sorted().flatMap { column ->
            val lon = column * step.lng
            joined(columns.getValue(column)).map { listOf(LatLon(it.from.toDouble(), lon), LatLon(it.to.toDouble(), lon)) }
        }
    return parallels + meridians
}

/** A stretch between two whole degrees. */
private data class Span(
    val from: Int,
    val to: Int,
)

/**
 * How far a grid line may sit outside a tile's edge, in steps, and still count as on it: the
 * rounding of an edge over a step, which divides 1° in steps like 0.02 only up to that rounding.
 */
private const val ON_EDGE = 1e-9

/** The first grid line, counted from 0 in steps of [step], on or north or east of [degrees]. */
private fun firstIndex(
    degrees: Int,
    step: Double,
): Long = ceil(degrees / step - ON_EDGE).toLong()

/** The last grid line, counted from 0 in steps of [step], on or south or west of [degrees]. */
private fun lastIndex(
    degrees: Int,
    step: Double,
): Long = floor(degrees / step + ON_EDGE).toLong()

/** [column] on the world from -180 to below 180, of [world] columns, so 180 and -180 are one. */
private fun onOneWorld(
    column: Long,
    world: Long,
): Long = if (world > 0) Math.floorMod(column + world / 2, world) - world / 2 else column

/** [spans] with every two that overlap or abut joined, west or south first. */
private fun joined(spans: List<Span>): List<Span> {
    val sorted = spans.sortedBy { it.from }
    val out = mutableListOf<Span>()
    for (span in sorted) {
        val last = out.lastOrNull()
        if (last != null && span.from <= last.to) {
            out[out.lastIndex] = Span(last.from, maxOf(last.to, span.to))
        } else {
            out += span
        }
    }
    return out
}
