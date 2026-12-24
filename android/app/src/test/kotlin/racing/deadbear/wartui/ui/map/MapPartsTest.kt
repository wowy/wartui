package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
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

    @Test
    fun `selected cell draws a closed ring in lon lat order when given its edges`() {
        val json = GeoJson.cell(CellBounds(south = 0.5, west = 0.25, north = 0.75, east = 0.375))

        assertTrue(json.contains(""""LineString","coordinates":[[0.25,0.5],[0.375,0.5],[0.375,0.75],[0.25,0.75],[0.25,0.5]]"""), json)
    }

    @Test
    fun `selected cell draws nothing when none is selected`() {
        assertEquals(GeoJson.EMPTY, GeoJson.cell(null))
    }
}
