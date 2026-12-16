package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.core.CellRun
import racing.deadbear.wartui.core.GridStep
import racing.deadbear.wartui.core.StoredTile
import racing.deadbear.wartui.ui.theme.WartuiColors
import java.io.File
import java.util.Locale
import javax.xml.parsers.DocumentBuilderFactory
import racing.deadbear.wartui.core.Heat as CoreHeat

class MapPartsTest {
    @Test
    fun `grid step widens when zoom falls`() {
        val steps = (0..20).map { gridStepDegrees(it.toDouble()) }

        assertEquals(steps.sortedDescending(), steps)
        assertTrue(gridStepDegrees(3.0) > gridStepDegrees(15.0))
    }

    @Test
    fun `graticule draws meridians when the view crosses the antimeridian`() {
        // The view's west edge, 170, lies east of its east edge, -170, as a map reports it there.
        val lines = graticuleLines(southWest = LatLon(10.0, 170.0), northEast = LatLon(20.0, -170.0), zoom = 6.0)

        val meridians = lines.filter { it.first().lon == it.last().lon }.map { it.first().lon }
        val parallels = lines.filter { it.first().lat == it.last().lat }
        assertTrue(meridians.isNotEmpty())
        assertTrue(meridians.min() <= 170.0 && meridians.max() >= 190.0, "meridians cover the view: $meridians")
        assertTrue(parallels.isNotEmpty())
        assertTrue(parallels.all { it.first().lon <= 170.0 && it.last().lon >= 190.0 }, "parallels cross the view")
    }

    @Test
    fun `graticule stays bounded when the view spans the world`() {
        // A view zoomed out past one world reports more than 360 degrees across.
        val lines = graticuleLines(southWest = LatLon(-85.0, -540.0), northEast = LatLon(85.0, 540.0), zoom = 0.0)

        val meridians = lines.filter { it.first().lon == it.last().lon }.map { it.first().lon }
        val step = gridStepDegrees(0.0)
        assertTrue(meridians.isNotEmpty())
        // One world, with a step of margin on each side.
        assertTrue(meridians.max() - meridians.min() <= 360.0 + 2 * step, "meridians span ${meridians.max() - meridians.min()}")
    }

    @Test
    fun `fit zoom stops at sixteen when the trail is short`() {
        // A few meters of trail would fill the view near zoom 20.
        assertEquals(16.0, fitZoom(19.6))
    }

    @Test
    fun `fit zoom keeps a wider fit when the trail is long`() {
        assertEquals(12.5, fitZoom(12.5))
    }

    @Test
    fun `heats give a color when asked for any heat`() {
        val colors = CoreHeat.entries.map { WartuiColors.Dark.heat(it.toKit()) }

        // The `when` is exhaustive, so every heat has a color; no two heats share one.
        assertEquals(CoreHeat.entries.size, colors.toSet().size)
    }

    @Test
    fun `map count reads as unique aps when given a total`() {
        // The resource as Android formats it, read from the module's own strings.
        val strings = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(File("src/main/res/values/strings.xml"))
        val nodes = strings.getElementsByTagName("string")
        val count = (0 until nodes.length).map { nodes.item(it) }.single { it.attributes.getNamedItem("name").nodeValue == "map_count" }

        assertEquals("~1,204 unique APs", String.format(Locale.US, count.textContent, 1204L))
    }

    // Territory fixtures are open ocean: near 0° N 0° E, or on the antimeridian.

    @Test
    fun `selected cell draws a closed ring in lon lat order when given its edges`() {
        val json = GeoJson.cell(CellBounds(south = 0.5, west = 0.25, north = 0.75, east = 0.375))

        assertTrue(json.contains(""""LineString","coordinates":[[0.25,0.5],[0.375,0.5],[0.375,0.75],[0.25,0.75],[0.25,0.5]]"""), json)
    }

    @Test
    fun `selected cell draws nothing when none is selected`() {
        assertEquals(GeoJson.EMPTY, GeoJson.cell(null))
    }

    @Test
    fun `territory polygon runs north and east when drawn from the south west corner`() {
        val json = GeoJson.territory(listOf(CellRun(south = 0.5, west = 0.25, cells = 1u, color = 0x112233u)), GridStep(0.25, 0.125))

        assertTrue(json.contains("[[[0.25,0.5],[0.375,0.5],[0.375,0.75],[0.25,0.75],[0.25,0.5]]]"), json)
    }

    @Test
    fun `territory polygon spans every cell when a run holds several`() {
        val json = GeoJson.territory(listOf(CellRun(south = 0.0, west = 0.0, cells = 3u, color = 0x112233u)), GridStep(0.5, 0.25))

        assertTrue(json.contains("[[[0.0,0.0],[0.75,0.0],[0.75,0.5],[0.0,0.5],[0.0,0.0]]]"), json)
    }

    @Test
    fun `territory polygon writes its color as lowercase hex when the color has leading zeros`() {
        val json = GeoJson.territory(listOf(CellRun(south = 0.0, west = 0.0, cells = 1u, color = 0x00AB0Cu)), GridStep(0.5, 0.5))

        assertTrue(json.contains(""""properties":{"color":"#00ab0c"}"""), json)
    }

    @Test
    fun `territory polygons stay one per record when two runs abut`() {
        val runs =
            listOf(
                CellRun(south = 0.0, west = 0.0, cells = 1u, color = 0xFF0000u),
                CellRun(south = 0.0, west = 0.5, cells = 1u, color = 0xFF0000u),
            )

        val json = GeoJson.territory(runs, GridStep(0.5, 0.5))

        assertEquals(2, Regex("\"Polygon\"").findAll(json).count())
    }

    /** Each line as (constant lat or lon, from, to), the axis it runs along named by [rows]. */
    private fun List<List<LatLon>>.rows() =
        filter { it.first().lat == it.last().lat }.map { Triple(it.first().lat, it.first().lon, it.last().lon) }.toSet()

    private fun List<List<LatLon>>.columns() =
        filter { it.first().lon == it.last().lon }.map { Triple(it.first().lon, it.first().lat, it.last().lat) }.toSet()

    @Test
    fun `territory grid draws n plus m lines when every tile of the window is stored`() {
        // Two tiles by two, half-degree cells: five rows and five columns.
        val tiles = listOf(StoredTile(0, 0, 0L), StoredTile(0, 1, 0L), StoredTile(1, 0, 0L), StoredTile(1, 1, 0L))

        val lines = territoryGridLines(tiles, GridStep(0.5, 0.5))

        assertEquals(10, lines.size)
        assertEquals((0..4).map { Triple(it * 0.5, 0.0, 2.0) }.toSet(), lines.rows())
        assertEquals((0..4).map { Triple(it * 0.5, 0.0, 2.0) }.toSet(), lines.columns())
    }

    @Test
    fun `territory grid draws a shared edge once when two tiles abut`() {
        val lines = territoryGridLines(listOf(StoredTile(0, 0, 0L), StoredTile(0, 1, 0L)), GridStep(0.5, 0.5))

        // Three rows across both tiles, and five columns, the one at 1° shared.
        assertEquals(setOf(Triple(0.0, 0.0, 2.0), Triple(0.5, 0.0, 2.0), Triple(1.0, 0.0, 2.0)), lines.rows())
        assertEquals(1, lines.count { it.first().lon == 1.0 && it.last().lon == 1.0 })
        assertEquals(8, lines.size)
    }

    @Test
    fun `territory grid draws nothing inside a tile when it is not stored`() {
        // Three tiles by three with the middle one, 1° to 2° each way, never stored.
        val tiles = (0..2).flatMap { south -> (0..2).map { west -> StoredTile(south, west, 0L) } }.filter { it.south != 1 || it.west != 1 }

        val lines = territoryGridLines(tiles, GridStep(0.5, 0.5))

        val crossesMiddle =
            lines.filter { line ->
                val (a, b) = line
                if (a.lat == b.lat) {
                    a.lat > 1.0 && a.lat < 2.0 && minOf(a.lon, b.lon) < 2.0 && maxOf(a.lon, b.lon) > 1.0
                } else {
                    a.lon > 1.0 && a.lon < 2.0 && minOf(a.lat, b.lat) < 2.0 && maxOf(a.lat, b.lat) > 1.0
                }
            }
        assertEquals(emptyList<List<LatLon>>(), crossesMiddle)
        // The row through the middle tile is drawn on each side of it.
        assertEquals(setOf(Triple(1.5, 0.0, 1.0), Triple(1.5, 2.0, 3.0)), lines.rows().filter { it.first == 1.5 }.toSet())
    }

    @Test
    fun `territory grid draws the antimeridian once when tiles lie on each side of it`() {
        val lines = territoryGridLines(listOf(StoredTile(0, 179, 0L), StoredTile(0, -180, 0L)), GridStep(0.5, 0.5))

        // No line crosses it: each row stays in its own tile's half.
        assertTrue(lines.all { line -> line.all { it.lon >= 179.0 } || line.all { it.lon <= -179.0 } }, "$lines")
        assertEquals(1, lines.count { line -> line.all { it.lon == 180.0 || it.lon == -180.0 } })
        assertEquals(setOf(Triple(0.0, -180.0, -179.0), Triple(0.0, 179.0, 180.0)), lines.rows().filter { it.first == 0.0 }.toSet())
    }

    @Test
    fun `territory grid draws lines only on the tile when the step does not divide a degree`() {
        val lines = territoryGridLines(listOf(StoredTile(1, 1, 0L)), GridStep(0.3, 0.3))

        val rows = lines.rows().map { it.first }.sorted()
        val columns = lines.columns().map { it.first }.sorted()
        assertEquals(3, rows.size, "$rows")
        assertEquals(3, columns.size, "$columns")
        listOf(1.2, 1.5, 1.8).forEachIndexed { i, at ->
            assertEquals(at, rows[i], 1e-9)
            assertEquals(at, columns[i], 1e-9)
        }
        // Every line stays on the tile, 1° to 2° each way.
        assertTrue(lines.flatten().all { it.lat in 1.0..2.0 && it.lon in 1.0..2.0 }, "$lines")
    }

    @Test
    fun `territory drawing outlines from the merge zoom only when it was read in the closest band`() {
        val closest = TerritoryDrawing(1L, GeoJson.EMPTY, GeoJson.EMPTY, drawZoom = 6.0, mergeZoom = 8.0, closest = true)
        val merged = TerritoryDrawing(2L, GeoJson.EMPTY, GeoJson.EMPTY, drawZoom = 6.0, mergeZoom = 8.0, closest = false)

        assertEquals(8.0, closest.outlineZoom)
        assertEquals(NO_OUTLINE_ZOOM, merged.outlineZoom)
    }

    @Test
    fun `territory grid draws nothing when no tile is stored`() {
        assertEquals(emptyList<List<LatLon>>(), territoryGridLines(emptyList(), GridStep(0.5, 0.5)))
    }

    @Test
    fun `padded window grows the view by half its span when a camera rests`() {
        assertEquals(ViewBounds(0.0, 0.0, 1.0, 1.0), padded(ViewBounds(0.25, 0.25, 0.75, 0.75)))
    }

    @Test
    fun `padded window holds latitude and unwraps longitude when the view crosses the antimeridian`() {
        val window = padded(ViewBounds(84.5, 179.5, 85.0, -179.5))

        assertEquals(ViewBounds(84.25, 179.0, 85.05, 181.0), window)
        assertTrue(window.contains(ViewBounds(84.6, -179.9, 84.9, -179.6)))
        assertTrue(!window.contains(ViewBounds(84.6, -178.9, 84.9, -178.6)))
    }
}
