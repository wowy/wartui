package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.eq
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.mapModel
import racing.deadbear.wartui.appcore.territoryModel
import racing.deadbear.wartui.appcore.territoryText
import racing.deadbear.wartui.appcore.territoryView
import racing.deadbear.wartui.core.GridStep
import racing.deadbear.wartui.core.MapBounds
import racing.deadbear.wartui.core.MapCamera
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.StoredTile
import racing.deadbear.wartui.core.TerritoryBand
import racing.deadbear.wartui.core.TerritoryCells
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TerritoryView
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.WartuiIntent
import kotlin.time.Duration.Companion.milliseconds

// Every place here is open ocean near 0° N 0° E, or on the antimeridian at the equator.
@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class TerritoryFollowerTest {
    @Mock private lateinit var core: AppCore

    private val dispatcher = StandardTestDispatcher()

    private val models = MutableStateFlow(appModel(map = mapModel(territory = territoryModel(TerritoryState.READY))))

    /** Half a degree square at zoom 10: its padded window is exactly 0° to 1° each way. */
    private val view = CameraView(LatLon(0.5, 0.5), zoom = 10.0, bounds = ViewBounds(0.25, 0.25, 0.75, 0.75))
    private val window = MapBounds(0.0, 0.0, 1.0, 1.0)

    /** Inside [window], at the same zoom. */
    private val inside = CameraView(LatLon(0.5, 0.5), zoom = 10.0, bounds = ViewBounds(0.375, 0.375, 0.625, 0.625))

    /** Two degrees east of [view], outside [window]. */
    private val outside = CameraView(LatLon(0.5, 2.5), zoom = 10.0, bounds = ViewBounds(0.25, 2.25, 0.75, 2.75))
    private val outsideWindow = MapBounds(0.0, 2.0, 1.0, 3.0)

    /** The core's refusal of a view past the cell cap, worded as the core words it. */
    private val refusedLine = TextLine("too many WDGWars territories in view: zoom in", Tone.HINT)
    private val tooMany = TerritoryCells.TooMany(0UL, refusedLine)

    private fun TestScope.follower(bench: BenchLog = NoBenchLog): TerritoryFollower {
        whenever(core.models).thenReturn(models)
        return TerritoryFollower(core, dispatcher, bench, testScheduler.timeSource).also { follower ->
            backgroundScope.launch { follower.run() }
            runCurrent()
        }
    }

    private fun overlay(territory: TerritoryModel) {
        models.value = appModel(map = mapModel(territory = territory))
    }

    private fun cells(
        color: String,
        revision: ULong = 0UL,
        band: TerritoryBand = TerritoryBand.CELLS,
    ) = TerritoryCells.View(territoryView(color, revision = revision, band = band))

    private fun camera(of: CameraView) =
        WartuiIntent.Map(MapIntent.Camera(MapCamera(of.bounds.south, of.bounds.west, of.bounds.north, of.bounds.east, of.zoom)))

    @Test
    fun `territory follower sends the camera when the overlay is off`() =
        runTest(dispatcher) {
            overlay(territoryModel(TerritoryState.OFF))
            val follower = follower()

            follower.rested(view)
            runCurrent()

            verify(core).send(camera(view))
            assertEquals(TerritoryDrawing.None, follower.drawing.value)
        }

    @Test
    fun `territory follower sends the camera when zoomed out past the draw boundary`() =
        runTest(dispatcher) {
            // The core reads a tap's zoom from the camera, so it hears a rest it draws nothing for.
            val far = view.copy(zoom = 4.0)
            val follower = follower()

            follower.rested(far)
            runCurrent()

            verify(core).send(camera(far))
            verifyBlocking(core, never()) { territoryCells(any(), any()) }
            assertEquals(TerritoryDrawing.None, follower.drawing.value)
        }

    @Test
    fun `territory follower reads the padded window when the camera rests at the draw zoom`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()

            follower.rested(view)
            runCurrent()

            val drawing = follower.drawing.value
            assertTrue(drawing.id != 0L, "a drawing is published")
            assertTrue(drawing.cells.contains("#ff0000"), drawing.cells)
            assertEquals(6.0, drawing.drawZoom)
        }

    @Test
    fun `territory follower draws the core's text as it is when a read lands`() =
        runTest(dispatcher) {
            val answer = cells("#ff0000")
            whenever { core.territoryCells(window, 10.0) }.thenReturn(answer)
            val follower = follower()

            follower.rested(view)
            runCurrent()

            assertSame(answer.v1.geojson, follower.drawing.value.cells)
        }

    @Test
    fun `territory follower draws empty text that counts as no territory when the view holds no cell`() =
        runTest(dispatcher) {
            val empty =
                TerritoryView(0UL, TerritoryBand.CELLS, GridStep(0.25, 0.25), territoryText(), 0u, 0UL, listOf(StoredTile(0, 0, 0L)))
            whenever { core.territoryCells(window, 10.0) }.thenReturn(TerritoryCells.View(empty))
            val follower = follower()
            val lines = mutableListOf<String>()
            val bench = MapBench(BenchLog { lines += it() }, testScheduler.timeSource)

            follower.rested(view)
            runCurrent()
            val drawing = follower.drawing.value
            bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing, rest = null)
            bench.frame(fully = false, encodingS = 0.001, renderingS = 0.001, drawCalls = 1, memBuffers = 1)
            bench.idle()

            assertTrue(drawing.id != 0L, "a drawing is published")
            assertEquals(GeoJson.EMPTY, drawing.cells)
            assertTrue(lines.last().startsWith("frames cause=idle territory=none "), lines.last())
        }

    @Test
    fun `territory follower reads again when the revision moves`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"), cells("#00ff00", revision = 1UL))
            val follower = follower()
            follower.rested(view)
            runCurrent()

            overlay(territoryModel(TerritoryState.READY, revision = 1UL))
            runCurrent()

            verifyBlocking(core, times(2)) { territoryCells(window, 10.0) }
            assertTrue(
                follower.drawing.value.cells
                    .contains("#00ff00"),
            )
        }

    @Test
    fun `territory follower reads nothing when the camera rests inside the loaded window`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()
            follower.rested(view)
            runCurrent()
            val first = follower.drawing.value

            follower.rested(inside)
            runCurrent()

            verifyBlocking(core, times(1)) { territoryCells(any(), any()) }
            assertEquals(first, follower.drawing.value)
        }

    @Test
    fun `territory follower reads again when the camera rests outside the loaded window`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            whenever { core.territoryCells(outsideWindow, 10.0) }.thenReturn(cells("#0000ff"))
            val follower = follower()
            follower.rested(view)
            runCurrent()

            follower.rested(outside)
            runCurrent()

            assertTrue(
                follower.drawing.value.cells
                    .contains("#0000ff"),
            )
        }

    @Test
    fun `territory follower reads again when the camera crosses the merge boundary`() =
        runTest(dispatcher) {
            overlay(territoryModel(TerritoryState.READY, drawZoom = 6.0, mergeZoom = 8.0))
            whenever { core.territoryCells(eq(window), any()) }.thenReturn(cells("#ff0000"))
            whenever { core.territoryCells(MapBounds(0.25, 0.25, 0.75, 0.75), 8.5) }.thenReturn(cells("#00ff00"))
            val follower = follower()
            follower.rested(view.copy(zoom = 7.0))
            runCurrent()

            // Closer in, inside the window, and still merged: nothing to read.
            follower.rested(inside.copy(zoom = 7.5))
            runCurrent()
            verifyBlocking(core, times(1)) { territoryCells(any(), any()) }

            // Inside the window again, but in the closest band.
            follower.rested(inside.copy(zoom = 8.5))
            runCurrent()
            assertTrue(
                follower.drawing.value.cells
                    .contains("#00ff00"),
            )
        }

    @Test
    fun `territory follower drops an answer when a newer rest overtakes it`() =
        runTest(dispatcher) {
            val stale = CompletableDeferred<TerritoryCells>()
            // The first answer lands whatever its cancellation, as a read racing it would.
            whenever { core.territoryCells(window, 10.0) } doSuspendableAnswer { withContext(NonCancellable) { stale.await() } }
            whenever { core.territoryCells(outsideWindow, 10.0) }.thenReturn(cells("#0000ff"))
            val follower = follower()
            follower.rested(view)
            runCurrent()

            follower.rested(outside)
            runCurrent()
            stale.complete(cells("#ff0000"))
            runCurrent()

            val drawing = follower.drawing.value
            assertTrue(drawing.cells.contains("#0000ff"), drawing.cells)
        }

    @Test
    fun `territory follower empties the drawing when the camera rests below the draw zoom`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()
            follower.rested(view)
            runCurrent()

            follower.rested(view.copy(zoom = 5.0))
            runCurrent()

            assertEquals(TerritoryDrawing.None, follower.drawing.value)
        }

    @Test
    fun `territory follower empties the drawing when the overlay turns off`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()
            follower.rested(view)
            runCurrent()

            overlay(territoryModel(TerritoryState.OFF))
            runCurrent()

            assertEquals(TerritoryDrawing.None, follower.drawing.value)
        }

    @Test
    fun `territory follower reads the bare view when the padded window is past the cap`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(tooMany)
            whenever { core.territoryCells(MapBounds(0.25, 0.25, 0.75, 0.75), 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()

            follower.rested(view)
            runCurrent()

            assertTrue(
                follower.drawing.value.cells
                    .contains("#ff0000"),
            )
        }

    @Test
    fun `territory follower reads again when the camera rests outside the bare view it fell back to`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(tooMany)
            whenever { core.territoryCells(MapBounds(0.25, 0.25, 0.75, 0.75), 10.0) }.thenReturn(cells("#ff0000"))
            whenever { core.territoryCells(MapBounds(0.0, 0.0, 0.5, 0.5), 10.0) }.thenReturn(cells("#0000ff"))
            val follower = follower()
            follower.rested(view)
            runCurrent()

            // Inside the refused padded window, but partly outside the bare view that was drawn.
            follower.rested(CameraView(LatLon(0.25, 0.25), zoom = 10.0, bounds = ViewBounds(0.125, 0.125, 0.375, 0.375)))
            runCurrent()

            assertTrue(
                follower.drawing.value.cells
                    .contains("#0000ff"),
                follower.drawing.value.cells,
            )
        }

    @Test
    fun `territory follower marks a drawing closest when it was read in the closest band`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()

            follower.rested(view)
            runCurrent()

            val drawing = follower.drawing.value
            assertTrue(drawing.closest)
            assertEquals(6.0, drawing.outlineZoom)
        }

    @Test
    fun `territory follower marks a drawing not closest when it was read in the merged band`() =
        runTest(dispatcher) {
            overlay(territoryModel(TerritoryState.READY, drawZoom = 6.0, mergeZoom = 8.0))
            whenever { core.territoryCells(window, 7.0) }.thenReturn(cells("#ff0000", band = TerritoryBand.MERGED))
            val follower = follower()

            follower.rested(view.copy(zoom = 7.0))
            runCurrent()

            val drawing = follower.drawing.value
            assertTrue(drawing.id != 0L, "a drawing is published")
            assertFalse(drawing.closest)
            // A pinch past 8 outlines nothing until the closest band's read lands.
            assertEquals(NO_OUTLINE_ZOOM, drawing.outlineZoom)
            assertEquals(GeoJson.EMPTY, drawing.grid)
        }

    @Test
    fun `territory follower empties the drawing when the bare view is past the cap too`() =
        runTest(dispatcher) {
            // The last stub that matches answers: every window at zoom 10 but the first is refused.
            whenever { core.territoryCells(any(), eq(10.0)) }.thenReturn(tooMany)
            whenever { core.territoryCells(outsideWindow, 10.0) }.thenReturn(cells("#0000ff"))
            whenever { core.territoryCells(any(), eq(11.0)) }.thenReturn(cells("#ff0000"))
            val follower = follower()
            follower.rested(outside)
            runCurrent()

            follower.rested(view)
            runCurrent()
            assertEquals(TerritoryDrawing.None, follower.drawing.value)

            // Closer in, inside the refused window: nothing stays empty that might now fit.
            follower.rested(inside.copy(zoom = 11.0))
            runCurrent()
            assertTrue(
                follower.drawing.value.cells
                    .contains("#ff0000"),
            )
        }

    @Test
    fun `territory follower reads again on the next change when the read answers off`() =
        runTest(dispatcher) {
            // The second answer's tag, 0, is behind the model's revision: it is drawn, and read once.
            whenever { core.territoryCells(window, 10.0) }.thenReturn(TerritoryCells.Off, cells("#ff0000"))
            val follower = follower()
            follower.rested(view)
            runCurrent()
            assertEquals(TerritoryDrawing.None, follower.drawing.value)

            overlay(territoryModel(TerritoryState.READY, revision = 1UL))
            runCurrent()

            assertTrue(
                follower.drawing.value.cells
                    .contains("#ff0000"),
            )
        }

    @Test
    fun `territory follower reads the window unwrapped when the view crosses the antimeridian`() =
        runTest(dispatcher) {
            // The map reports a view across the antimeridian with its west edge east of its east.
            val across = CameraView(LatLon(0.0, 180.0), zoom = 10.0, bounds = ViewBounds(-0.25, 179.75, 0.25, -179.75))
            whenever { core.territoryCells(MapBounds(-0.5, 179.5, 0.5, 180.5), 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()
            follower.rested(across)
            runCurrent()

            // Wholly east of the antimeridian, inside the window's east half.
            follower.rested(CameraView(LatLon(0.0, -179.75), zoom = 10.0, bounds = ViewBounds(-0.125, -179.875, 0.125, -179.625)))
            runCurrent()

            verifyBlocking(core, times(1)) { territoryCells(any(), any()) }
            assertTrue(
                follower.drawing.value.cells
                    .contains("#ff0000"),
            )
        }

    @Test
    fun `territory follower keeps the old drawing while a read runs`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            whenever { core.territoryCells(outsideWindow, 10.0) } doSuspendableAnswer { awaitCancellation() }
            val follower = follower()
            follower.rested(view)
            runCurrent()
            val first = follower.drawing.value

            follower.rested(outside)
            runCurrent()

            assertEquals(first, follower.drawing.value)
            assertTrue(
                follower.drawing.value.cells
                    .contains("#ff0000"),
            )
        }

    @Test
    fun `territory follower logs the read build and drawn lines when benched`() =
        runTest(dispatcher) {
            val lines = mutableListOf<String>()
            val answer =
                TerritoryCells.View(
                    // The counts are the record's own: the text alone could not give five cells.
                    TerritoryView(
                        revision = 0UL,
                        band = TerritoryBand.CELLS,
                        step = GridStep(0.25, 0.25),
                        geojson = territoryText("#ff0000", "#00ff00"),
                        runs = 2u,
                        cells = 5UL,
                        tiles = listOf(StoredTile(0, 0, 0L)),
                    ),
                )
            whenever { core.territoryCells(window, 10.0) } doSuspendableAnswer {
                delay(12)
                answer
            }
            val follower = follower(BenchLog { lines += it() })

            follower.rested(view)
            runCurrent()
            advanceTimeBy(12)
            runCurrent()

            val drawing = follower.drawing.value
            // The first number went to the empty plan before the first rest.
            assertEquals(
                listOf(
                    "read seq=2 padded=true read_ms=12.0 zoom=10.00 answer=view band=CELLS runs=2 cells=5 tiles=1",
                    "build seq=2 build_ms=0.0 cells_chars=${answer.v1.geojson.length} grid_chars=${drawing.grid.length}",
                    "drawn seq=2 rest_to_drawn_ms=12.0",
                ),
                lines,
            )
        }

    @Test
    fun `territory follower marks a drawing with its rest only when the read served one`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"), cells("#00ff00", revision = 1UL))
            val follower = follower()
            follower.rested(view)
            runCurrent()
            val served = follower.drawing.value
            advanceTimeBy(30)

            overlay(territoryModel(TerritoryState.READY, revision = 1UL))
            runCurrent()

            val changed = follower.drawing.value
            assertNotEquals(served.id, changed.id)
            assertEquals(30.milliseconds, served.rest?.elapsedNow())
            assertNull(changed.rest)
        }

    @Test
    fun `territory follower logs a kept rest when the window covers it`() =
        runTest(dispatcher) {
            val lines = mutableListOf<String>()
            whenever { core.territoryCells(window, 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower(BenchLog { lines += it() })
            follower.rested(view)
            runCurrent()
            lines.clear()

            follower.rested(inside)
            runCurrent()

            assertEquals(listOf("kept"), lines)
        }

    @Test
    fun `territory follower logs no coordinate when benched`() =
        runTest(dispatcher) {
            val lines = mutableListOf<String>()
            // Distinctive digits: none may reach a line, in any rounding.
            val placed = CameraView(LatLon(12.3456, -45.6789), zoom = 10.0, bounds = ViewBounds(12.3456, -45.6789, 12.4567, -45.5678))
            val answer =
                TerritoryCells.View(
                    TerritoryView(
                        revision = 0UL,
                        band = TerritoryBand.CELLS,
                        step = GridStep(0.25, 0.25),
                        geojson = territoryText("#ff0000"),
                        runs = 1u,
                        cells = 1UL,
                        tiles = listOf(StoredTile(12, -46, 0L)),
                    ),
                )
            // Past the cap padded, so both the padded and the bare read log.
            whenever { core.territoryCells(any(), eq(10.0)) }.thenReturn(tooMany, answer)
            val follower = follower(BenchLog { lines += it() })

            follower.rested(placed)
            runCurrent()

            assertEquals(4, lines.size, lines.toString())
            for (digits in listOf("12.3", "12.4", "45.6", "45.5", "3456", "6789", "4567", "5678", "-46")) {
                assertTrue(lines.none { digits in it }, "$digits in $lines")
            }
        }

    @Test
    fun `territory follower publishes the core's line when the padded and bare reads are refused`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(any(), eq(10.0)) }.thenReturn(tooMany)
            val follower = follower()

            follower.rested(view)
            runCurrent()

            assertEquals(refusedLine, follower.refused.value)
            assertEquals(TerritoryDrawing.None, follower.drawing.value)
        }

    @Test
    fun `territory follower publishes no line when only the padded read is refused`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(window, 10.0) }.thenReturn(tooMany)
            whenever { core.territoryCells(MapBounds(0.25, 0.25, 0.75, 0.75), 10.0) }.thenReturn(cells("#ff0000"))
            val follower = follower()

            follower.rested(view)
            runCurrent()

            assertNull(follower.refused.value)
        }

    @Test
    fun `territory follower keeps the refused line while a later read runs`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(any(), eq(10.0)) }.thenReturn(tooMany)
            whenever { core.territoryCells(outsideWindow, 10.0) } doSuspendableAnswer { awaitCancellation() }
            val follower = follower()
            follower.rested(view)
            runCurrent()

            follower.rested(outside)
            runCurrent()

            assertEquals(refusedLine, follower.refused.value)
        }

    @Test
    fun `territory follower clears the refused line when a later read draws`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(any(), eq(10.0)) }.thenReturn(tooMany)
            whenever { core.territoryCells(outsideWindow, 10.0) }.thenReturn(cells("#0000ff"))
            val follower = follower()
            follower.rested(view)
            runCurrent()

            follower.rested(outside)
            runCurrent()

            assertNull(follower.refused.value)
            assertTrue(
                follower.drawing.value.cells
                    .contains("#0000ff"),
            )
        }

    @Test
    fun `territory follower clears the refused line when the overlay turns off`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(any(), eq(10.0)) }.thenReturn(tooMany)
            val follower = follower()
            follower.rested(view)
            runCurrent()

            overlay(territoryModel(TerritoryState.OFF))
            runCurrent()

            assertNull(follower.refused.value)
        }

    @Test
    fun `territory follower clears the refused line when the camera rests below the draw zoom`() =
        runTest(dispatcher) {
            whenever { core.territoryCells(any(), eq(10.0)) }.thenReturn(tooMany)
            val follower = follower()
            follower.rested(view)
            runCurrent()

            follower.rested(view.copy(zoom = 5.0))
            runCurrent()

            assertNull(follower.refused.value)
        }

    @Test
    fun `territory follower pads the window by half the view on each side`() {
        // `docs/territory-findings.md` § "The overlay on a phone": at 0.25 an ordinary pan leaves
        // the window and its edge stays blank until a read lands.
        assertEquals(0.5, PAD)
        assertEquals(ViewBounds(0.0, 0.0, 1.0, 1.0), padded(view.bounds))
    }

    @Test
    fun `no bench log never builds its text`() {
        var built = false

        NoBenchLog.line {
            built = true
            "read"
        }

        assertFalse(built)
    }
}
