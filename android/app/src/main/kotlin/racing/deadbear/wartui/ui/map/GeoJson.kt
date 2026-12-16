package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.core.CellRun
import racing.deadbear.wartui.core.GridStep
import racing.deadbear.wartui.core.Here
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/**
 * The trail, "here" and the WDGWars territories as GeoJSON text, which a map source parses in
 * native code. Kept apart from the map's own types so the shapes are plain functions.
 */
internal object GeoJson {
    /** The property a trail feature carries its heat in, which the line layer's color matches on. */
    const val HEAT = "heat"

    /** One line feature per segment, so a break between two segments is left undrawn. */
    fun trail(segments: List<DrawnSegment>): String =
        collection(segments.filter { it.points.isNotEmpty() }) { segment ->
            // A line needs two positions: a segment of one point draws as a dot under round caps.
            val points = if (segment.points.size == 1) segment.points + segment.points else segment.points
            feature(lineString(points), """{"$HEAT":"${segment.heat.name}"}""")
        }

    /** The phone's dot, and its accuracy ring when the fix gives one. */
    fun here(here: Here?): String {
        if (here == null) return EMPTY
        val at = LatLon(here.lat, here.lon)
        val ring = here.accuracyM?.takeIf { it > 0.0 }?.let { feature(polygon(ring(at, it))) }
        return collection(listOfNotNull(ring, feature(point(at)))) { it }
    }

    /** The property a territory polygon carries its gang's color in, as `#rrggbb`. */
    const val COLOR = "color"

    /**
     * One polygon per record the core gave, each from its south-west corner, which is where a
     * cell's latitude and longitude put it, north and east by [step]; a run of n cells is n steps
     * wide. Records are never merged here: the core alone decides which cells read as one run.
     */
    fun territory(
        cells: List<CellRun>,
        step: GridStep,
    ): String =
        collection(cells) { run ->
            val east = run.west + run.cells.toDouble() * step.lng
            val north = run.south + step.lat
            val ring =
                listOf(
                    LatLon(run.south, run.west),
                    LatLon(run.south, east),
                    LatLon(north, east),
                    LatLon(north, run.west),
                    LatLon(run.south, run.west),
                )
            feature(polygon(ring), """{"$COLOR":"${hex(run.color)}"}""")
        }

    /** The selected cell's closed ring, south-west first, as one line: the map outlines it over the cells. */
    fun cell(bounds: CellBounds?): String {
        if (bounds == null) return EMPTY
        val ring =
            listOf(
                LatLon(bounds.south, bounds.west),
                LatLon(bounds.south, bounds.east),
                LatLon(bounds.north, bounds.east),
                LatLon(bounds.north, bounds.west),
                LatLon(bounds.south, bounds.west),
            )
        return collection(listOf(ring)) { feature(lineString(it)) }
    }

    /** Lines, as the graticule and the territories' grid draw them. */
    fun lines(lines: List<List<LatLon>>): String = collection(lines) { feature(lineString(it)) }

    const val EMPTY = """{"type":"FeatureCollection","features":[]}"""

    private fun <T> collection(
        items: List<T>,
        write: (T) -> String,
    ): String =
        items.joinToString(separator = ",", prefix = """{"type":"FeatureCollection","features":[""", postfix = "]}", transform = write)

    private fun feature(
        geometry: String,
        properties: String = "{}",
    ) = """{"type":"Feature","geometry":$geometry,"properties":$properties}"""

    private fun point(at: LatLon) = """{"type":"Point","coordinates":${position(at)}}"""

    private fun lineString(points: List<LatLon>) = """{"type":"LineString","coordinates":${positions(points)}}"""

    private fun polygon(ring: List<LatLon>) = """{"type":"Polygon","coordinates":[${positions(ring)}]}"""

    private fun positions(points: List<LatLon>) = points.joinToString(separator = ",", prefix = "[", postfix = "]", transform = ::position)

    // Double.toString is the same in every locale, so a decimal comma never reaches the JSON.
    private fun position(at: LatLon) = "[${at.lon},${at.lat}]"

    /** `0xRRGGBB` as `#rrggbb`, lowercase and zero-padded, with no locale's formatting. */
    private fun hex(color: UInt) = "#" + (color and RGB).toString(HEX).padStart(RGB_DIGITS, '0')

    private const val RGB = 0xFFFFFFu
    private const val HEX = 16
    private const val RGB_DIGITS = 6
}

private const val RING_POINTS = 48
private const val METERS_PER_DEGREE = 111_320.0

/** A closed ring of [radiusM] meters around [center], close enough to a circle at a fix's scale. */
internal fun ring(
    center: LatLon,
    radiusM: Double,
): List<LatLon> {
    val dLat = radiusM / METERS_PER_DEGREE
    val dLon = radiusM / (METERS_PER_DEGREE * cos(center.lat * PI / 180.0).coerceAtLeast(0.01))
    val points =
        (0 until RING_POINTS).map { step ->
            val angle = 2 * PI * step / RING_POINTS
            LatLon(center.lat + dLat * sin(angle), center.lon + dLon * cos(angle))
        }
    return points + points.first()
}
