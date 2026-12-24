package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.clearInvocations
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.ui.kit.Heat

@ExtendWith(MockitoExtension::class)
class MapBinderTest {
    @Mock private lateinit var surface: MapSurface

    @Mock private lateinit var fresh: MapSurface

    private fun segment(
        seq: UInt,
        lat: Double = 10.0,
    ) = DrawnSegment(seq, listOf(LatLon(lat, 20.0), LatLon(lat + 0.001, 20.0)), Heat.Few)

    private val state =
        MapUiState(
            epoch = 1u,
            closed = listOf(segment(1u)),
            open = segment(2u),
            here = Here(10.0, 20.0, 5.0),
            camera = CameraMove(1L, CameraTarget.Point(LatLon(10.0, 20.0))),
            basemap = Basemap.Streets,
        )

    @Test
    fun `map binder sets closed segments when the list grows`() {
        val binder = MapBinder()
        binder.bind(state, surface)
        val grown = state.copy(closed = state.closed + segment(2u))

        binder.bind(grown, surface)

        verify(surface).setClosed(grown.closed)
    }

    @Test
    fun `map binder sets closed segments when epoch moves and the length is the same`() {
        val binder = MapBinder()
        binder.bind(state, surface)
        val other = state.copy(epoch = 2u, closed = listOf(segment(1u, lat = 10.5)))

        binder.bind(other, surface)

        verify(surface).setClosed(other.closed)
    }

    @Test
    fun `map binder moves camera once when a camera move repeats`() {
        val binder = MapBinder()

        binder.bind(state, surface)
        binder.bind(state.copy(here = Here(10.001, 20.0, 5.0)), surface)

        verify(surface, times(1)).moveCamera(any())
    }

    @Test
    fun `map binder leaves closed segments alone when only the open one moved`() {
        val binder = MapBinder()
        binder.bind(state, surface)
        val moved = segment(2u, lat = 10.002)

        binder.bind(state.copy(open = moved), surface)

        verify(surface, times(1)).setClosed(any())
        verify(surface).setOpen(moved)
    }

    @Test
    fun `map binder applies everything when given a fresh surface`() {
        val binder = MapBinder()
        binder.bind(state, surface)

        // The tab was left and opened again: a new map, the same state.
        binder.bind(state, fresh)

        verify(fresh).setBasemap(Basemap.Streets)
        verify(fresh).setClosed(state.closed)
        verify(fresh).setOpen(state.open)
        verify(fresh).setHere(state.here)
        verify(fresh).moveCamera(CameraTarget.Point(LatLon(10.0, 20.0)))
    }

    /** The operator zoomed in and panned after move 1, then left the tab. */
    private val rest =
        Resting(CameraView(LatLon(10.002, 20.003), zoom = 17.5, bounds = ViewBounds(10.001, 20.002, 10.003, 20.004)), afterMove = 1L)

    @Test
    fun `map binder restores the resting view when given a fresh surface`() {
        MapBinder().bind(state.copy(resting = rest), fresh)

        verify(fresh).restore(rest.view)
    }

    @Test
    fun `map binder moves the camera after restoring when the move is newer than the rest`() {
        // A new capture's fit, published after the rest.
        val fit = CameraMove(2L, CameraTarget.Bounds(LatLon(10.0, 20.0), LatLon(10.01, 20.02)))

        MapBinder().bind(state.copy(camera = fit, resting = rest), fresh)

        val order = inOrder(fresh)
        order.verify(fresh).restore(rest.view)
        order.verify(fresh).moveCamera(fit.to)
    }

    @Test
    fun `map binder skips a move older than the rest when given a fresh surface`() {
        MapBinder().bind(state.copy(resting = rest), fresh)

        verify(fresh, never()).moveCamera(any())
    }

    @Test
    fun `map binder leaves a known surface alone when only the rest changed`() {
        val binder = MapBinder()
        binder.bind(state, surface)
        clearInvocations(surface)

        binder.bind(state.copy(resting = rest), surface)

        verifyNoInteractions(surface)
    }

    private fun tiles(revision: ULong) = TerritoryTiles(revision, drawZoom = 6.0, mergeZoom = 7.5, tileMaxZoom = 14)

    @Test
    fun `map binder sets the territories when given a fresh surface`() {
        val drawn = state.copy(territoryTiles = tiles(3u))
        val binder = MapBinder()
        binder.bind(drawn, surface)

        binder.bind(drawn, fresh)

        verify(fresh).setTerritories(tiles(3u))
    }

    @Test
    fun `map binder sets the territories when their revision moves`() {
        val binder = MapBinder()
        binder.bind(state.copy(territoryTiles = tiles(1u)), surface)

        binder.bind(state.copy(territoryTiles = tiles(2u)), surface)

        val order = inOrder(surface)
        order.verify(surface).setTerritories(tiles(1u))
        order.verify(surface).setTerritories(tiles(2u))
    }

    @Test
    fun `map binder clears the territories when the overlay goes off`() {
        val binder = MapBinder()
        binder.bind(state.copy(territoryTiles = tiles(1u)), surface)

        binder.bind(state, surface)

        verify(surface).setTerritories(null)
    }

    @Test
    fun `map binder leaves the territories alone when another field changes`() {
        val binder = MapBinder()
        binder.bind(state.copy(territoryTiles = tiles(1u)), surface)

        // An equal value, made again as each state is.
        binder.bind(state.copy(territoryTiles = tiles(1u), here = Here(10.001, 20.0, 5.0)), surface)

        verify(surface, times(1)).setTerritories(any())
    }

    private fun box(
        countLine: String = "12 APs",
        north: Double = 0.505,
    ) = SelectedCellBox(SelectedOutline(CellBounds(0.5, 0.25, north, 0.26), fromZoom = 6.0), "Synthetic Gang", countLine)

    @Test
    fun `map binder sets the selected cell when the state holds one`() {
        MapBinder().bind(state.copy(selected = box()), surface)

        verify(surface).setSelected(box().outline)
    }

    @Test
    fun `map binder clears the selected cell when a fresh surface is given none`() {
        MapBinder().bind(state, fresh)

        verify(fresh).setSelected(null)
    }

    @Test
    fun `map binder leaves the selected cell alone when it repeats`() {
        val binder = MapBinder()
        val selected = state.copy(selected = box())
        binder.bind(selected, surface)

        binder.bind(selected.copy(here = Here(10.001, 20.0, 5.0)), surface)

        verify(surface, times(1)).setSelected(any())
    }

    @Test
    fun `map binder leaves the selected cell alone when only its words change`() {
        val binder = MapBinder()
        binder.bind(state.copy(selected = box()), surface)

        binder.bind(state.copy(selected = box(countLine = "13 APs")), surface)

        verify(surface, times(1)).setSelected(any())
    }

    @Test
    fun `map binder sets the selected cell again when another cell is selected`() {
        val binder = MapBinder()
        binder.bind(state.copy(selected = box()), surface)

        binder.bind(state.copy(selected = box(north = 0.51)), surface)

        verify(surface).setSelected(box(north = 0.51).outline)
    }

    @Test
    fun `map binder sets the selected cell when given a fresh surface`() {
        val selected = state.copy(selected = box())
        val binder = MapBinder()
        binder.bind(selected, surface)

        binder.bind(selected, fresh)

        verify(fresh).setSelected(box().outline)
    }

    @Test
    fun `map binder picks no basemap when preferences have not loaded`() {
        MapBinder().bind(state.copy(basemap = null), surface)

        verify(surface, never()).setBasemap(any())
    }

    @Test
    fun `map binder sets grid when streets are off`() {
        MapBinder().bind(state.copy(basemap = Basemap.Grid), surface)

        verify(surface).setBasemap(Basemap.Grid)
    }
}
