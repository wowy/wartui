package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.mapModel
import racing.deadbear.wartui.appcore.territoryModel
import racing.deadbear.wartui.appcore.territoryView
import racing.deadbear.wartui.appcore.trailDelta
import racing.deadbear.wartui.appcore.trailSegment
import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.core.MapCamera
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.MapModel
import racing.deadbear.wartui.core.MapPoint
import racing.deadbear.wartui.core.SelectedCell
import racing.deadbear.wartui.core.TerritoryBand
import racing.deadbear.wartui.core.TerritoryCells
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.TrailDelta
import racing.deadbear.wartui.core.TrailState
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.map.TileCache
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.ui.NoTerritory
import racing.deadbear.wartui.ui.TerritoryLines

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class MapViewModelTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var prefs: PhonePrefs

    @Mock private lateinit var tiles: TileCache

    private val dispatcher = StandardTestDispatcher()

    private val models = MutableStateFlow(appModel())

    private val saved = MutableStateFlow<PhonePrefsState?>(PhonePrefsState())

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun TestScope.viewModel(bench: Boolean = false): MapViewModel {
        whenever(core.models).thenReturn(models)
        whenever(prefs.state).thenReturn(saved)
        return MapViewModel(core, prefs, tiles, dispatcher, bench).also { advanceUntilIdle() }
    }

    /** The core answers the follower's first ask with [delta], then holds the next ask open. */
    private suspend fun trailIs(delta: TrailDelta) {
        whenever { core.nextTrail(0u, 0u, 0UL) }.thenReturn(delta)
        whenever { core.nextTrail(delta.epoch, delta.closed.lastOrNull()?.seq ?: 0u, delta.rev) } doSuspendableAnswer
            { awaitCancellation() }
    }

    private fun show(map: MapModel) {
        models.value = appModel(map = map)
    }

    @Test
    fun `map view model sends visible when tab is shown`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.shown()

            verify(core).send(WartuiIntent.Map(MapIntent.Visible(true)))
        }

    @Test
    fun `map view model sends not visible when app goes to background`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.hidden()

            verify(core).send(WartuiIntent.Map(MapIntent.Visible(false)))
        }

    @Test
    fun `map view model publishes a camera move to here when follow is on`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel()
            val first = map.uiState.value.camera

            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.001, 20.0, 5.0)))
            advanceUntilIdle()

            assertEquals(CameraTarget.Point(LatLon(10.0, 20.0)), first?.to)
            val next = map.uiState.value.camera
            assertEquals(CameraTarget.Point(LatLon(10.001, 20.0)), next?.to)
            assertTrue((next?.id ?: 0L) > (first?.id ?: 0L), "a new move has a new id")
        }

    @Test
    fun `map view model keeps the rest with the latest move id when the camera rests`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel()
            val moved = map.uiState.value.camera
            val view = CameraView(LatLon(10.002, 20.003), zoom = 17.5, bounds = ViewBounds(10.001, 20.002, 10.003, 20.004))

            map.cameraRested(view)
            advanceUntilIdle()

            assertTrue((moved?.id ?: 0L) > 0L, "a move was published before the rest")
            assertEquals(Resting(view, afterMove = moved?.id ?: 0L), map.uiState.value.resting)
        }

    @Test
    fun `map view model stops following and publishes the move when a bench camera arrives`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel(bench = true)
            val followed = map.uiState.value.camera
            val sweep = CameraTarget.Sweep(from = CameraTarget.Jump(LatLon(1.0, 2.0), 7.0), toZoom = 10.0, durationMs = 3000)

            map.benchCamera(BenchCamera(sweep, overlay = null))
            // Following would move the camera back to the next "here".
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.001, 20.0, 5.0)))
            advanceUntilIdle()

            assertTrue(followed != null, "follow moved the camera first")
            assertFalse(map.uiState.value.following)
            assertEquals(
                sweep,
                map.uiState.value.camera
                    ?.to,
            )
            assertTrue(
                (
                    map.uiState.value.camera
                        ?.id ?: 0L
                ) > (followed?.id ?: 0L),
                "a new move has a new id",
            )
        }

    @Test
    fun `map view model stops following when map is dragged`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel()
            val before = map.uiState.value.camera

            map.dragged()
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.001, 20.0, 5.0)))
            advanceUntilIdle()

            assertFalse(map.uiState.value.following)
            assertEquals(before, map.uiState.value.camera)
        }

    @Test
    fun `map view model publishes a fit once when saved capture loads`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u, closed = listOf(trailSegment(1u, 10.0 to 20.0, 10.01 to 20.02))))
            show(mapModel(epoch = 1u, state = TrailState.Saved, title = null))
            val map = viewModel()
            val fit = map.uiState.value.camera

            // The phone moves while the saved trail is shown.
            show(mapModel(epoch = 1u, state = TrailState.Saved, title = null, here = Here(10.5, 20.5, 5.0)))
            advanceUntilIdle()

            assertEquals(CameraTarget.Bounds(LatLon(10.0, 20.0), LatLon(10.01, 20.02)), fit?.to)
            assertEquals(fit, map.uiState.value.camera)
            assertFalse(map.uiState.value.following)
        }

    @Test
    fun `map view model keeps follow when watched capture stops`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u, closed = listOf(trailSegment(1u, 10.0 to 20.0, 10.01 to 20.02))))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.01, 20.02, 5.0)))
            val map = viewModel()

            // The scan stops: the same epoch, now saved.
            show(mapModel(epoch = 1u, state = TrailState.Saved, here = Here(10.01, 20.02, 5.0)))
            advanceUntilIdle()

            assertTrue(map.uiState.value.following)
            assertEquals(
                CameraTarget.Point(LatLon(10.01, 20.02)),
                map.uiState.value.camera
                    ?.to,
            )
        }

    @Test
    fun `map view model ignores model when its epoch is not the trails`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            // The model has moved to the next capture before its trail has.
            show(mapModel(epoch = 2u, state = TrailState.Live, totalAps = 50UL, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel()

            val state = map.uiState.value
            assertNull(state.title)
            assertNull(state.totalAps)
            assertEquals(TrailState.Loading, state.trail)
            assertFalse(state.following)
            assertNull(state.camera)
        }

    @Test
    fun `map view model fits the saved trail again when the map is reset`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u, closed = listOf(trailSegment(1u, 10.0 to 20.0, 10.01 to 20.02))))
            show(mapModel(epoch = 1u, state = TrailState.Saved, title = null, here = Here(10.5, 20.5, 5.0)))
            val map = viewModel()
            val fit = map.uiState.value.camera
            map.recenter()
            advanceUntilIdle()

            map.reset()
            advanceUntilIdle()

            val state = map.uiState.value
            assertEquals(CameraTarget.Bounds(LatLon(10.0, 20.0), LatLon(10.01, 20.02)), state.camera?.to)
            assertTrue((state.camera?.id ?: 0L) > (fit?.id ?: 0L), "the fit is a new move")
            assertFalse(state.following)
        }

    @Test
    fun `map view model moves to here at street zoom when the map is reset`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel()
            map.dragged()

            map.reset()
            advanceUntilIdle()
            val reset = map.uiState.value.camera
            // A new model with the phone where it was.
            show(mapModel(epoch = 1u, state = TrailState.Live, totalAps = 7UL, here = Here(10.0, 20.0, 5.0)))
            advanceUntilIdle()

            assertEquals(CameraTarget.Point(LatLon(10.0, 20.0), zoom = STREET_ZOOM), reset?.to)
            assertTrue(map.uiState.value.following)
            assertEquals(reset, map.uiState.value.camera)
        }

    @Test
    fun `map view model follows again when the map is reset`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live))
            val map = viewModel()
            map.dragged()

            map.reset()
            advanceUntilIdle()
            val reset = map.uiState.value
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.0, 20.0, 5.0)))
            advanceUntilIdle()

            assertTrue(reset.following)
            assertNull(reset.camera)
            assertEquals(
                CameraTarget.Point(LatLon(10.0, 20.0)),
                map.uiState.value.camera
                    ?.to,
            )
        }

    @Test
    fun `map view model publishes a new camera move when reset twice`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel()

            map.reset()
            advanceUntilIdle()
            val first = map.uiState.value.camera
            map.reset()
            advanceUntilIdle()

            val second = map.uiState.value.camera
            assertEquals(first?.to, second?.to)
            assertTrue((second?.id ?: 0L) > (first?.id ?: 0L), "a second reset is a new move")
        }

    @Test
    fun `map view model sends show with no capture when live view is tapped`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.showDefault()

            verify(core).send(WartuiIntent.Map(MapIntent.Show(capture = null)))
        }

    @Test
    fun `map view model follows here when a position arrives with no capture shown`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Position, title = null))
            val map = viewModel()
            val before = map.uiState.value

            show(mapModel(epoch = 1u, state = TrailState.Position, title = null, here = Here(10.0, 20.0, 5.0)))
            advanceUntilIdle()

            assertTrue(before.following)
            assertNull(before.camera)
            val state = map.uiState.value
            assertTrue(state.following)
            assertEquals(CameraTarget.Point(LatLon(10.0, 20.0)), state.camera?.to)
        }

    @Test
    fun `map view model shows no count or legend when no capture is shown`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Position, title = null))
            val map = viewModel()

            val state = map.uiState.value
            assertEquals(TrailState.Position, state.trail)
            assertNull(state.totalAps)
            assertTrue(state.legend.isEmpty())
        }

    @Test
    fun `map view model moves to here at street zoom when reset with no capture shown`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Position, title = null, here = Here(10.0, 20.0, 5.0)))
            val map = viewModel()
            map.dragged()

            map.reset()
            advanceUntilIdle()

            val state = map.uiState.value
            assertEquals(CameraTarget.Point(LatLon(10.0, 20.0), zoom = STREET_ZOOM), state.camera?.to)
            assertTrue(state.following)
        }

    @Test
    fun `map view model follows here again when the live map replaces a saved trail`() =
        runTest(dispatcher) {
            val live = CompletableDeferred<TrailDelta>()
            whenever { core.nextTrail(0u, 0u, 0UL) }
                .thenReturn(trailDelta(epoch = 1u, closed = listOf(trailSegment(1u, 10.0 to 20.0, 10.01 to 20.02))))
            whenever { core.nextTrail(1u, 1u, 1UL) } doSuspendableAnswer { live.await() }
            whenever { core.nextTrail(2u, 0u, 1UL) } doSuspendableAnswer { awaitCancellation() }
            show(mapModel(epoch = 1u, state = TrailState.Saved, title = null, here = Here(10.5, 20.5, 5.0), pinned = true))
            val map = viewModel()
            val saved = map.uiState.value

            show(mapModel(epoch = 2u, state = TrailState.Position, title = null, here = Here(10.5, 20.5, 5.0)))
            live.complete(trailDelta(epoch = 2u))
            advanceUntilIdle()

            assertFalse(saved.following)
            assertTrue(saved.pinned)
            val state = map.uiState.value
            assertTrue(state.following)
            assertFalse(state.pinned)
            assertTrue(state.closed.isEmpty())
            assertEquals(CameraTarget.Point(LatLon(10.5, 20.5)), state.camera?.to)
        }

    @Test
    fun `map view model picks grid when streets are off`() =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(streetsOnMap = false)

            val map = viewModel()

            assertEquals(Basemap.Grid, map.uiState.value.basemap)
        }

    @Test
    fun `map view model picks no basemap when preferences have not loaded`() =
        runTest(dispatcher) {
            saved.value = null

            val map = viewModel()

            assertNull(map.uiState.value.basemap)
        }

    @Test
    fun `map view model clears tiles when the grid style loads`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.styleLoaded(Basemap.Grid)
            advanceUntilIdle()

            verifyBlocking(tiles) { clear() }
        }

    @Test
    fun `map view model leaves tiles when the street style loads`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.styleLoaded(Basemap.Streets)
            advanceUntilIdle()

            verifyNoInteractions(tiles)
        }

    @Test
    fun `map view model saves the territories switch when it is flipped`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.setTerritories(true)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(territoriesShown = true), change.firstValue(PhonePrefsState()))
        }

    @Test
    fun `map view model opens and closes the layers sheet when layers is tapped and dismissed`() =
        runTest(dispatcher) {
            val map = viewModel()
            assertFalse(map.uiState.value.layersOpen)

            map.openLayers()
            advanceUntilIdle()
            assertTrue(map.uiState.value.layersOpen)

            map.closeLayers()
            advanceUntilIdle()
            assertFalse(map.uiState.value.layersOpen)
        }

    @Test
    fun `map view model shows the territories switch when preferences have loaded`() =
        runTest(dispatcher) {
            saved.value = null
            val map = viewModel()
            assertNull(map.uiState.value.territoriesOn)

            saved.value = PhonePrefsState(territoriesShown = true)
            advanceUntilIdle()

            assertEquals(true, map.uiState.value.territoriesOn)
        }

    @Test
    fun `map view model shows the lines of each territory state when the model changes`() =
        runTest(dispatcher) {
            val map = viewModel()
            val needsKey = TextLine("a WDGWars key is needed", Tone.WARNING)
            val zoomIn = TextLine("zoom in to see WDGWars territories", Tone.HINT)
            val fetching = TextLine("fetching WDGWars territories", Tone.HINT)
            val partMissing = TextLine("no WDGWars territory data for part of the view", Tone.WARNING)
            val failed = TextLine("the WDGWars territory data could not be saved", Tone.FAULT)
            val cases =
                listOf(
                    territoryModel(TerritoryState.OFF) to NoTerritory,
                    territoryModel(TerritoryState.NEEDS_KEY, line = needsKey) to
                        NoTerritory.copy(lines = listOf(needsKey), sheetLines = listOf(needsKey), offersKeys = true),
                    territoryModel(TerritoryState.ZOOMED_OUT, line = zoomIn) to
                        NoTerritory.copy(lines = listOf(zoomIn), sheetLines = listOf(zoomIn), mapLine = zoomIn),
                    territoryModel(TerritoryState.FETCHING, line = fetching) to
                        NoTerritory.copy(lines = listOf(fetching), offersCancel = true),
                    territoryModel(TerritoryState.READY, told = failed) to
                        NoTerritory.copy(lines = listOf(failed), sheetLines = listOf(failed)),
                    territoryModel(TerritoryState.PARTLY_MISSING, line = partMissing) to
                        NoTerritory.copy(lines = listOf(partMissing), sheetLines = listOf(partMissing), mapLine = partMissing),
                )

            cases.forEach { (territory, expected: TerritoryLines) ->
                show(mapModel(territory = territory))
                advanceUntilIdle()

                assertEquals(expected, map.uiState.value.territory, "${territory.state}")
            }
        }

    /** A view near 0° N 0° E, open ocean, at zoom 10. */
    private val ocean = CameraView(LatLon(0.5, 0.5), zoom = 10.0, bounds = ViewBounds(0.25, 0.25, 0.75, 0.75))

    @Test
    fun `map view model sends the camera when the camera rests`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.cameraRested(ocean)
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Map(MapIntent.Camera(MapCamera(0.25, 0.25, 0.75, 0.75, 10.0))))
        }

    @Test
    fun `map view model sends the tapped place when the map is tapped`() =
        runTest(dispatcher) {
            val map = viewModel()

            map.tapped(LatLon(0.5, 0.25))

            verify(core).send(WartuiIntent.Map(MapIntent.Tap(MapPoint(0.5, 0.25))))
        }

    @Test
    fun `map view model keeps following when the map is tapped`() =
        runTest(dispatcher) {
            trailIs(trailDelta(epoch = 1u))
            show(mapModel(epoch = 1u, state = TrailState.Live, here = Here(0.5, 0.5, 5.0)))
            val map = viewModel()

            map.tapped(LatLon(0.5, 0.25))
            advanceUntilIdle()

            assertTrue(map.uiState.value.following)
        }

    @Test
    fun `map view model shows the selected cell when the model holds one`() =
        runTest(dispatcher) {
            val cell = SelectedCell(0.5, 0.25, 0.505, 0.26, "Synthetic Gang", 0x112233u, 12u, "12 APs")
            show(mapModel(territory = territoryModel(TerritoryState.READY, drawZoom = 7.0, selected = cell)))
            val map = viewModel()

            assertEquals(
                SelectedCellBox(SelectedOutline(CellBounds(0.5, 0.25, 0.505, 0.26), fromZoom = 7.0), "Synthetic Gang", "12 APs"),
                map.uiState.value.selected,
            )
        }

    @Test
    fun `map view model shows no selected cell when the model holds none`() =
        runTest(dispatcher) {
            show(mapModel(territory = territoryModel(TerritoryState.READY)))
            val map = viewModel()

            assertNull(map.uiState.value.selected)
        }

    @Test
    fun `map view model shows the territory drawing when a read lands`() =
        runTest(dispatcher) {
            show(mapModel(territory = territoryModel(TerritoryState.READY)))
            val view = territoryView("#ff0000")
            whenever { core.territoryCells(any(), any()) }.thenReturn(TerritoryCells.View(view))
            val map = viewModel()

            map.cameraRested(ocean)
            advanceUntilIdle()

            val drawing = map.uiState.value.territoryDrawing
            assertTrue(drawing.id != 0L, "a drawing is published")
            assertEquals(view.geojson, drawing.cells)
        }

    /** The core's refusal of a view past the cell cap, worded as the core words it. */
    private val tooManyLine = TextLine("too many WDGWars territories in view: zoom in", Tone.HINT)
    private val tooMany = TerritoryCells.TooMany(0UL, tooManyLine)

    @Test
    fun `map view model shows the core's line over the map when the view is past the cell cap`() =
        runTest(dispatcher) {
            show(mapModel(territory = territoryModel(TerritoryState.READY)))
            whenever { core.territoryCells(any(), any()) }.thenReturn(tooMany)
            val map = viewModel()

            map.cameraRested(ocean)
            advanceUntilIdle()

            assertEquals(tooManyLine, map.uiState.value.territory.mapLine)
            assertEquals(TerritoryDrawing.None, map.uiState.value.territoryDrawing)
        }

    @Test
    fun `map view model shows the refused line over the model's map line when both stand`() =
        runTest(dispatcher) {
            val partMissing = TextLine("no WDGWars territory data for part of the view", Tone.WARNING)
            show(mapModel(territory = territoryModel(TerritoryState.PARTLY_MISSING, line = partMissing)))
            whenever { core.territoryCells(any(), any()) }.thenReturn(tooMany)
            val map = viewModel()

            map.cameraRested(ocean)
            advanceUntilIdle()

            assertEquals(tooManyLine, map.uiState.value.territory.mapLine)
            // The sheet and the page keep the model's own lines.
            assertEquals(listOf(partMissing), map.uiState.value.territory.lines)
        }

    @Test
    fun `map view model clears the refused line when a later read draws`() =
        runTest(dispatcher) {
            show(mapModel(territory = territoryModel(TerritoryState.READY)))
            whenever { core.territoryCells(any(), any()) }.thenReturn(tooMany, tooMany, TerritoryCells.View(territoryView("#ff0000")))
            val map = viewModel()
            map.cameraRested(ocean)
            advanceUntilIdle()

            map.cameraRested(ocean.copy(zoom = 11.0))
            advanceUntilIdle()

            assertNull(map.uiState.value.territory.mapLine)
        }

    @Test
    fun `map view model clears the refused line when the overlay turns off`() =
        runTest(dispatcher) {
            show(mapModel(territory = territoryModel(TerritoryState.READY)))
            whenever { core.territoryCells(any(), any()) }.thenReturn(tooMany)
            val map = viewModel()
            map.cameraRested(ocean)
            advanceUntilIdle()

            show(mapModel(territory = territoryModel(TerritoryState.OFF)))
            advanceUntilIdle()

            assertEquals(NoTerritory, map.uiState.value.territory)
        }

    @Test
    fun `map view model clears the refused line when the camera rests below the draw zoom`() =
        runTest(dispatcher) {
            show(mapModel(territory = territoryModel(TerritoryState.READY)))
            whenever { core.territoryCells(any(), any()) }.thenReturn(tooMany)
            val map = viewModel()
            map.cameraRested(ocean)
            advanceUntilIdle()

            map.cameraRested(ocean.copy(zoom = 5.0))
            advanceUntilIdle()

            assertNull(map.uiState.value.territory.mapLine)
        }

    @Test
    fun `map view model publishes the jump when a bench camera places the camera`() =
        runTest(dispatcher) {
            val map = viewModel(bench = true)
            val place = CameraTarget.Jump(LatLon(1.0, 2.0), 7.0)

            map.benchCamera(BenchCamera(place, overlay = null))
            advanceUntilIdle()

            assertEquals(
                place,
                map.uiState.value.camera
                    ?.to,
            )
        }

    /** Boundaries that differ, so each band and the tap fall at a zoom of their own. */
    private val boundaries = territoryModel(drawZoom = 6.0, mergeZoom = 8.0, tapZoom = 10.0)

    private fun TestScope.restedAt(
        map: MapViewModel,
        zoom: Double,
    ): ZoomReadout? {
        map.cameraRested(ocean.copy(zoom = zoom))
        advanceUntilIdle()
        return map.uiState.value.zoomReadout
    }

    @Test
    fun `map view model shows no zoom readout when the camera rests outside a bench build`() =
        runTest(dispatcher) {
            show(mapModel(territory = boundaries))
            val map = viewModel(bench = false)

            assertNull(restedAt(map, 9.0))
        }

    @Test
    fun `map view model shows no zoom readout when a bench build has had no rest`() =
        runTest(dispatcher) {
            show(mapModel(territory = boundaries))
            val map = viewModel(bench = true)

            assertNull(map.uiState.value.zoomReadout)
        }

    @Test
    fun `map view model shows the rested zoom when a bench camera rests`() =
        runTest(dispatcher) {
            show(mapModel(territory = boundaries))
            val map = viewModel(bench = true)

            assertEquals(9.25, restedAt(map, 9.25)?.zoom)
        }

    @Test
    fun `map view model names the band by the model boundaries when a bench camera rests`() =
        runTest(dispatcher) {
            show(mapModel(territory = boundaries))
            val map = viewModel(bench = true)

            assertEquals(TerritoryBand.HIDDEN, restedAt(map, 5.9)?.band)
            assertEquals(TerritoryBand.MERGED, restedAt(map, 6.0)?.band)
            assertEquals(TerritoryBand.MERGED, restedAt(map, 7.9)?.band)
            assertEquals(TerritoryBand.CELLS, restedAt(map, 8.0)?.band)
            assertEquals(TerritoryBand.CELLS, restedAt(map, 12.0)?.band)
        }

    @Test
    fun `map view model says a tap selects from the tap zoom when a bench camera rests`() =
        runTest(dispatcher) {
            show(mapModel(territory = boundaries))
            val map = viewModel(bench = true)

            assertEquals(false, restedAt(map, 9.9)?.taps)
            assertEquals(true, restedAt(map, 10.0)?.taps)
        }

    @Test
    fun `map view model names the new band when the model boundaries change`() =
        runTest(dispatcher) {
            show(mapModel(territory = boundaries))
            val map = viewModel(bench = true)
            restedAt(map, 7.0)

            show(mapModel(territory = territoryModel(drawZoom = 6.0, mergeZoom = 7.0, tapZoom = 7.0)))
            advanceUntilIdle()

            assertEquals(ZoomReadout(zoom = 7.0, band = TerritoryBand.CELLS, taps = true), map.uiState.value.zoomReadout)
        }
}
