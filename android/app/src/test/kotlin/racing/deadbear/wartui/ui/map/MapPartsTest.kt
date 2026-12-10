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
}
