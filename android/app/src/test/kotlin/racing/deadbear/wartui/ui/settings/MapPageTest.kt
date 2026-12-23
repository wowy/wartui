package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.appcore.streetsKeepModel
import racing.deadbear.wartui.appcore.territoryModel
import racing.deadbear.wartui.core.KeepProgress
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.StreetsArea
import racing.deadbear.wartui.core.StreetsChoice
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.ui.KeepLines
import racing.deadbear.wartui.ui.NoStreetsKeep
import racing.deadbear.wartui.ui.NoTerritory
import racing.deadbear.wartui.ui.StreetsKeepLines
import racing.deadbear.wartui.ui.keepLines
import racing.deadbear.wartui.ui.streetsEstimate
import racing.deadbear.wartui.ui.streetsKeepLines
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
    private val stored = TextLine("3,120 cells stored, the oldest 2 h old", Tone.HINT)
    private val refreshed = TextLine("refreshed 3,120 cells within 80 km", Tone.OK)
    private val running = KeepProgress(on = 2u, of = 5u, line = "2 of 5")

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

    @Test
    fun `keep lines offer nothing when the overlay is off`() {
        // Whatever the core still holds, off shows no choice, button or line.
        val off = territoryModel(TerritoryState.OFF, keepProgress = running, keepTold = refreshed, stored = stored)

        assertEquals(KeepLines(offered = false, offersRefresh = false, offersCancel = false, lines = emptyList()), keepLines(off))
    }

    @Test
    fun `keep lines offer nothing when no key is set`() {
        val noKey = territoryModel(TerritoryState.NEEDS_KEY, line = needsKey, keepTold = refreshed, stored = stored)

        assertEquals(KeepLines(offered = false, offersRefresh = false, offersCancel = false, lines = emptyList()), keepLines(noKey))
    }

    @Test
    fun `keep lines offer refresh and show the stored line when idle`() {
        val idle = territoryModel(TerritoryState.READY, stored = stored)

        assertEquals(KeepLines(offered = true, offersRefresh = true, offersCancel = false, lines = listOf(stored)), keepLines(idle))
    }

    @Test
    fun `keep lines offer cancel and show progress when a keep runs`() {
        val keeping = territoryModel(TerritoryState.FETCHING, line = fetching, keepProgress = running, stored = stored)

        assertEquals(
            KeepLines(
                offered = true,
                offersRefresh = false,
                offersCancel = true,
                lines = listOf(TextLine("2 of 5", Tone.HINT), stored),
            ),
            keepLines(keeping),
        )
    }

    @Test
    fun `keep lines offer refresh and show how it ended when a keep has ended`() {
        val ended = territoryModel(TerritoryState.READY, keepTold = refreshed, stored = stored)

        assertEquals(
            KeepLines(offered = true, offersRefresh = true, offersCancel = false, lines = listOf(refreshed, stored)),
            keepLines(ended),
        )
    }

    private val streetsRadii =
        listOf(
            StreetsChoice(KeepRadius.SMALL, "80 km", "to zoom 11, 2,310 tiles, up to 50 MB"),
            StreetsChoice(KeepRadius.MEDIUM, "160 km", "to zoom 10, 2,288 tiles, up to 50 MB"),
            StreetsChoice(KeepRadius.LARGE, "400 km", "to zoom 9, 2,890 tiles, up to 50 MB"),
        )
    private val streetsRunning = KeepProgress(on = 1_200u, of = 2_288u, line = "1,200 of 2,288 tiles, 18.3 MB")
    private val streetsKept = TextLine("saved 2,288 street tiles to zoom 10 within 160 km", Tone.OK)
    private val streetsTotal = TextLine("2 of 5 offline areas saved, 62.4 MB", Tone.HINT)
    private val streetsNext = TextLine("saving here adds an area", Tone.HINT)

    /** Two areas, newest first, in the core's style; no line names a place. */
    private val streetsAreas =
        listOf(
            StreetsArea(9u, TextLine("saved 3 hours ago, 160 km, 2,288 tiles to zoom 10, 31.2 MB, here", Tone.HINT)),
            StreetsArea(4u, TextLine("saved 3 days ago, 80 km, 2,310 tiles to zoom 11, 31.2 MB, 190 km away", Tone.HINT)),
        )

    @Test
    fun `streets keep lines offer nothing when the streets are off`() {
        val model =
            streetsKeepModel(
                radii = streetsRadii,
                progress = streetsRunning,
                told = streetsKept,
                total = streetsTotal,
                areas = streetsAreas,
                next = streetsNext,
            )

        assertEquals(NoStreetsKeep, streetsKeepLines(model, streetsOn = false))
    }

    @Test
    fun `streets keep lines offer refresh and show nothing more when idle with nothing held`() {
        assertEquals(
            StreetsKeepLines(offered = true, offersRefresh = true, offersCancel = false, lines = emptyList(), offersRemove = true),
            streetsKeepLines(streetsKeepModel(radii = streetsRadii), streetsOn = true),
        )
    }

    @Test
    fun `streets keep lines carry what a keep here does the total and each area as the core gives them when idle`() {
        val model = streetsKeepModel(radii = streetsRadii, total = streetsTotal, areas = streetsAreas, next = streetsNext)

        assertEquals(
            StreetsKeepLines(
                offered = true,
                offersRefresh = true,
                offersCancel = false,
                next = streetsNext,
                lines = emptyList(),
                total = streetsTotal,
                areas = streetsAreas,
                offersRemove = true,
            ),
            streetsKeepLines(model, streetsOn = true),
        )
    }

    @Test
    fun `streets keep lines offer cancel and show progress first and offer no removal when a keep runs`() {
        val model = streetsKeepModel(progress = streetsRunning, total = streetsTotal, areas = streetsAreas, next = streetsNext)

        assertEquals(
            StreetsKeepLines(
                offered = true,
                offersRefresh = false,
                offersCancel = true,
                next = streetsNext,
                lines = listOf(TextLine(streetsRunning.line, Tone.HINT)),
                total = streetsTotal,
                areas = streetsAreas,
                offersRemove = false,
            ),
            streetsKeepLines(model, streetsOn = true),
        )
    }

    @Test
    fun `streets keep lines offer cancel and no removal when a keep waits for a position`() {
        val waiting = KeepProgress(on = 0u, of = 0u, line = "waiting for a position: the phone's location is off")

        val lines = streetsKeepLines(streetsKeepModel(progress = waiting, areas = streetsAreas), streetsOn = true)

        assertTrue(lines.offersCancel)
        assertFalse(lines.offersRemove)
        assertEquals(listOf(TextLine(waiting.line, Tone.HINT)), lines.lines)
    }

    @Test
    fun `streets keep lines show how the last keep ended apart from the total`() {
        val lines = streetsKeepLines(streetsKeepModel(told = streetsKept, total = streetsTotal), streetsOn = true)

        assertTrue(lines.offersRefresh)
        assertEquals(listOf(streetsKept), lines.lines)
        assertEquals(streetsTotal, lines.total)
    }

    @Test
    fun `streets estimate reads the chosen radius estimate as the core words it`() {
        val model = streetsKeepModel(radii = streetsRadii)

        assertEquals("to zoom 10, 2,288 tiles, up to 50 MB", streetsEstimate(model, KeepRadius.MEDIUM))
        assertNull(streetsEstimate(streetsKeepModel(), KeepRadius.MEDIUM))
    }
}
