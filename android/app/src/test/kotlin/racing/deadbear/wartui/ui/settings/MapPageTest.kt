package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.appcore.territoryModel
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.ui.NoTerritory
import racing.deadbear.wartui.ui.territoryLines

class MapPageTest {
    private val mib = 1024L * 1024

    // Sample lines in the core's style; the core words them, and the page draws them as given.
    private val needsKey = TextLine("a WDGWars key is needed", Tone.WARNING)
    private val zoomIn = TextLine("zoom in to see WDGWars territories", Tone.HINT)
    private val fetching = TextLine("fetching WDGWars territories", Tone.HINT)
    private val partMissing = TextLine("no WDGWars territory data for part of the view", Tone.WARNING)
    private val failed = TextLine("the WDGWars territory data could not be saved", Tone.FAULT)
    private val age = TextLine("5 h old", Tone.WARNING)

    @Test
    fun `map page rounds saved size to the nearest tenth of a megabyte`() {
        assertEquals(124L, savedTenths(12 * mib + 4 * mib / 10))
        assertEquals(1L, savedTenths(mib / 20 + 1))
    }

    @Test
    fun `map page reads saved size as none when it is under half a tenth`() {
        // The emptied database keeps its schema, a few pages, which reads as 0 MB rather than 0.0.
        assertEquals(0L, savedTenths(0))
        assertEquals(0L, savedTenths(mib / 20))
    }

    @Test
    fun `territory lines show nothing when the overlay is off`() {
        // Whatever the core still holds, off shows no line, button or age.
        val off = territoryModel(TerritoryState.OFF, age = age, told = failed)

        assertEquals(NoTerritory, territoryLines(off))
    }

    @Test
    fun `territory lines offer api keys when no key is set`() {
        val lines = territoryLines(territoryModel(TerritoryState.NEEDS_KEY, line = needsKey))

        assertEquals(listOf(needsKey), lines.lines)
        assertTrue(lines.offersKeys)
        assertFalse(lines.offersCancel)
    }

    @Test
    fun `territory lines show the core line when zoomed out`() {
        val lines = territoryLines(territoryModel(TerritoryState.ZOOMED_OUT, line = zoomIn))

        assertEquals(listOf(zoomIn), lines.lines)
        assertFalse(lines.offersKeys)
        assertFalse(lines.offersCancel)
    }

    @Test
    fun `territory lines show the core line when part of the view is missing`() {
        val lines = territoryLines(territoryModel(TerritoryState.PARTLY_MISSING, line = partMissing))

        assertEquals(listOf(partMissing), lines.lines)
        assertFalse(lines.offersKeys)
        assertFalse(lines.offersCancel)
    }

    @Test
    fun `territory lines offer cancel when a fetch runs`() {
        val lines = territoryLines(territoryModel(TerritoryState.FETCHING, line = fetching))

        assertEquals(listOf(fetching), lines.lines)
        assertTrue(lines.offersCancel)
        assertFalse(lines.offersKeys)
    }

    @Test
    fun `territory sheet lines leave out the fetch line when a fetch runs`() {
        // The fetch line is progress, which the page shows beside CANCEL; the sheet shows what is in the way.
        assertEquals(emptyList<TextLine>(), territoryLines(territoryModel(TerritoryState.FETCHING, line = fetching)).sheetLines)
        assertEquals(listOf(failed), territoryLines(territoryModel(TerritoryState.FETCHING, line = fetching, told = failed)).sheetLines)
    }

    @Test
    fun `territory sheet lines match the page lines when no fetch runs`() {
        listOf(
            territoryModel(TerritoryState.NEEDS_KEY, line = needsKey, told = failed),
            territoryModel(TerritoryState.ZOOMED_OUT, line = zoomIn),
            territoryModel(TerritoryState.READY, told = failed),
            territoryModel(TerritoryState.PARTLY_MISSING, line = partMissing, told = failed),
        ).forEach { model ->
            val lines = territoryLines(model)
            assertEquals(lines.lines, lines.sheetLines, "${model.state}")
        }
    }

    @Test
    fun `territory map line shows the core line when zoomed out or part of the view is missing`() {
        assertEquals(zoomIn, territoryLines(territoryModel(TerritoryState.ZOOMED_OUT, line = zoomIn)).mapLine)
        assertEquals(partMissing, territoryLines(territoryModel(TerritoryState.PARTLY_MISSING, line = partMissing, told = failed)).mapLine)
    }

    @Test
    fun `territory map line stays empty when the sheet and the page carry the line`() {
        listOf(
            territoryModel(TerritoryState.OFF, line = zoomIn),
            territoryModel(TerritoryState.NEEDS_KEY, line = needsKey),
            territoryModel(TerritoryState.FETCHING, line = fetching),
            territoryModel(TerritoryState.READY, told = failed),
        ).forEach { model ->
            assertNull(territoryLines(model).mapLine, "${model.state}")
        }
    }

    @Test
    fun `territory map line shows the refused line over the core line when a view is past the cell cap`() {
        val tooMany = TextLine("too many WDGWars territories in view: zoom in", Tone.HINT)
        listOf(
            territoryModel(TerritoryState.NEEDS_KEY, line = needsKey),
            territoryModel(TerritoryState.FETCHING, line = fetching),
            territoryModel(TerritoryState.READY, told = failed),
            territoryModel(TerritoryState.ZOOMED_OUT, line = zoomIn),
            territoryModel(TerritoryState.PARTLY_MISSING, line = partMissing),
        ).forEach { model ->
            val lines = territoryLines(model, refused = tooMany)
            assertEquals(tooMany, lines.mapLine, "${model.state}")
            // The page and the sheet keep the core's own lines.
            assertEquals(territoryLines(model).lines, lines.lines, "${model.state}")
        }
    }

    @Test
    fun `territory map line shows no refused line when the overlay is off`() {
        val tooMany = TextLine("too many WDGWars territories in view: zoom in", Tone.HINT)

        assertEquals(NoTerritory, territoryLines(territoryModel(TerritoryState.OFF), refused = tooMany))
    }

    @Test
    fun `territory lines show no line when ready`() {
        val lines = territoryLines(territoryModel(TerritoryState.READY))

        assertEquals(emptyList<TextLine>(), lines.lines)
        assertFalse(lines.offersKeys)
        assertFalse(lines.offersCancel)
    }

    @Test
    fun `territory lines put the told failure after the core line`() {
        val lines = territoryLines(territoryModel(TerritoryState.PARTLY_MISSING, line = partMissing, told = failed))

        assertEquals(listOf(partMissing, failed), lines.lines)
    }

    @Test
    fun `territory lines carry the core age when the overlay is on`() {
        TerritoryState.entries.filter { it != TerritoryState.OFF }.forEach { state ->
            assertEquals(age, territoryLines(territoryModel(state, age = age)).age, "$state")
            assertNull(territoryLines(territoryModel(state)).age, "$state")
        }
    }

    @Test
    fun `refresh after steps through every age in order`() {
        val steps = generateSequence(RefreshAge.HALF_HOUR) { it.longer() }.toList()

        assertEquals(RefreshAge.entries.toList(), steps)
        assertEquals(steps.reversed(), generateSequence(RefreshAge.ONE_DAY) { it.shorter() }.toList())
    }

    @Test
    fun `refresh after stops at each end`() {
        assertNull(RefreshAge.HALF_HOUR.shorter())
        assertNull(RefreshAge.ONE_DAY.longer())
        assertEquals(RefreshAge.SIX_HOURS, RefreshAge.THREE_HOURS.longer())
        assertEquals(RefreshAge.TWO_HOURS, RefreshAge.THREE_HOURS.shorter())
    }
}
