package racing.deadbear.wartui.ui.map

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import racing.deadbear.wartui.BuildConfig
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.MapCamera
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.MapModel
import racing.deadbear.wartui.core.MapPoint
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TrailState
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.map.TileCache
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.ui.territoryLines

/**
 * The Map tab's state: the trail [TrailFollower] reads, the model's words for it, and where the
 * camera goes. It is the activity's, not the tab's, so the trail and the camera's last rest
 * outlive leaving the tab. It moves no camera: it publishes a [CameraMove], which [MapBinder]
 * applies.
 *
 * Follow and fit are decided once per epoch, when its first delta and a model of that epoch past
 * `Loading` have both arrived: follow starts on for the live map, with a running capture or with
 * none, and off for a saved trail, which is fitted once its points are held. A capture that stops
 * while shown keeps its epoch, so it keeps its follow flag and its camera, and coming back to it
 * fits nothing again.
 *
 * Each time the grid style loads it clears [tiles]: a street tile requested before the switch to
 * the grid can land in the cache after [racing.deadbear.wartui.platform.map.MapPrefsWatch]
 * cleared it, and once the grid has loaded the streets' sources are gone with their requests.
 *
 * The layers sheet's switch saves the phone's preference, which
 * [racing.deadbear.wartui.platform.prefs.TerritorySync] sends on to the core. The map reads the
 * territories from the core itself, a tile at a time: all it needs is [MapUiState.territoryTiles],
 * whose revision moves with each commit, while the tab is hidden too.
 *
 * A tap on the map goes to the core as its place alone, whatever the overlay's state: the core
 * finds the cell, applies the toggle and ignores a tap below its tap zoom. The selected cell comes
 * back in the model, and a tap leaves following alone.
 *
 * [bench] adds the bench build's [ZoomReadout]: a release ships a debug build, so `DEBUG` cannot
 * keep it out. A bench build also passes [fetchWatch], which counts what each territory fetch
 * brought.
 */
class MapViewModel(
    private val core: AppCore,
    private val prefs: PhonePrefs,
    private val tiles: TileCache,
    private val bench: Boolean = BuildConfig.BENCH,
    fetchWatch: TerritoryFetchWatch? = null,
) : ViewModel() {
    private val follower = TrailFollower(core)

    private val fold = MutableStateFlow(Fold(model = core.models.value.map))

    val uiState: StateFlow<MapUiState> =
        fold
            .map { it.ui(bench) }
            .stateIn(viewModelScope, SharingStarted.Eagerly, fold.value.ui(bench))

    init {
        viewModelScope.launch { follower.run() }
        viewModelScope.launch {
            follower.trail.filterNotNull().collect { trail -> fold.update { it.copy(trail = trail).settled() } }
        }
        viewModelScope.launch {
            core.models
                .map { it.map }
                .distinctUntilChanged()
                .collect { model -> fold.update { it.copy(model = model).settled() } }
        }
        viewModelScope.launch {
            prefs.state
                .map { loaded -> loaded?.let { if (it.streetsOnMap) Basemap.Streets else Basemap.Grid } }
                .distinctUntilChanged()
                .collect { basemap -> fold.update { it.copy(basemap = basemap) } }
        }
        fetchWatch?.let { watch ->
            viewModelScope.launch {
                core.models
                    .map { it.map.territory.state }
                    .distinctUntilChanged()
                    .collect(watch::on)
            }
        }
        viewModelScope.launch {
            prefs.state
                .map { it?.territoriesShown }
                .distinctUntilChanged()
                .collect { on -> fold.update { it.copy(territoriesOn = on) } }
        }
    }

    /** The tab is on screen: the core reads the trail only while it is. */
    fun shown() = core.send(WartuiIntent.Map(MapIntent.Visible(true)))

    /** The tab is left, or the app goes to the background. */
    fun hidden() = core.send(WartuiIntent.Map(MapIntent.Visible(false)))

    /**
     * The operator tapped LIVE VIEW, or the Map tab from another tab: show the live map, which is
     * the running capture, or with none the phone's position alone.
     */
    fun showDefault() = core.send(WartuiIntent.Map(MapIntent.Show(capture = null)))

    /** The operator tapped RE-CENTER: the camera goes to "here", at the zoom it holds, and stays on it. */
    fun recenter() = fold.update { it.copy(following = true, followedTo = null).settled() }

    /**
     * The operator tapped the Map tab while it is shown: the camera goes back to where the tab puts
     * it for the trail shown, as a new move even if it is the last one again.
     */
    fun reset() = fold.update { it.reset() }

    /** The operator tapped the map at [at]. */
    fun tapped(at: LatLon) = core.send(WartuiIntent.Map(MapIntent.Tap(MapPoint(at.lat, at.lon))))

    /**
     * A bench's camera from adb ([benchCamera]): following stops, or it would move the camera back,
     * and the move publishes as any other. Its overlay sets the switch as LAYERS does.
     */
    fun benchCamera(camera: BenchCamera) {
        camera.move?.let { to -> fold.update { it.copy(following = false).moved(to) } }
        camera.overlay?.let(::setTerritories)
    }

    /** The operator dragged the map, so it stops following. */
    fun dragged() = fold.update { it.copy(following = false) }

    /**
     * The camera came to rest at [view], after whichever move was published last. The core is told
     * on every rest, the overlay off and zoomed out included: it decides what to fetch from it, and
     * a tap's zoom is read from it.
     */
    fun cameraRested(view: CameraView) {
        fold.update { it.copy(resting = Resting(view, afterMove = it.camera?.id ?: 0L)) }
        val bounds = view.bounds
        val at = MapCamera(south = bounds.south, west = bounds.west, north = bounds.north, east = bounds.east, zoom = view.zoom)
        core.send(WartuiIntent.Map(MapIntent.Camera(at)))
    }

    /** The operator tapped LAYERS. */
    fun openLayers() = fold.update { it.copy(layersOpen = true) }

    /** The layers sheet was dismissed, or left for the API keys page. */
    fun closeLayers() = fold.update { it.copy(layersOpen = false) }

    /** The layers sheet's WDGWars territories switch. */
    fun setTerritories(on: Boolean) {
        viewModelScope.launch { prefs.update { it.copy(territoriesShown = on) } }
    }

    /** The map has loaded [basemap]'s style. */
    fun styleLoaded(basemap: Basemap) {
        when (basemap) {
            Basemap.Grid -> viewModelScope.launch { tiles.clear() }
            Basemap.Streets -> Unit
        }
    }
}

/** Everything the ViewModel holds, folded from the trail, the model and the operator's taps. */
private data class Fold(
    val trail: Trail? = null,
    val model: MapModel,
    /** The latest model of the trail's epoch. */
    val shown: MapModel? = null,
    val basemap: Basemap? = null,
    /** The epoch whose follow and fit are decided, 0 for none: epochs start at 1. */
    val decided: UInt = 0u,
    val fitPending: Boolean = false,
    val following: Boolean = false,
    /** Where the camera last went for "here", so an unmoved position moves nothing. */
    val followedTo: LatLon? = null,
    val camera: CameraMove? = null,
    val resting: Resting? = null,
    val territoriesOn: Boolean? = null,
    val layersOpen: Boolean = false,
)

private fun Fold.settled(): Fold {
    val trail = trail ?: return this
    val shown = model.takeIf { it.epoch == trail.epoch } ?: shown?.takeIf { it.epoch == trail.epoch }
    var next = copy(shown = shown)
    if (shown != null && decided != trail.epoch) {
        next =
            when (shown.state) {
                // A first read under way: a saved trail's points have not arrived.
                TrailState.Loading -> {
                    next
                }

                TrailState.Position, TrailState.Live, is TrailState.Empty -> {
                    next.copy(
                        decided = trail.epoch,
                        following = true,
                        followedTo = null,
                        fitPending = false,
                    )
                }

                TrailState.Saved -> {
                    next.copy(decided = trail.epoch, following = false, fitPending = true)
                }
            }
    }
    if (next.fitPending) {
        fit(trail)?.let { next = next.moved(it).copy(fitPending = false) }
    }
    val here = model.here?.let { LatLon(it.lat, it.lon) }
    if (next.following && here != null && here != next.followedTo) {
        next = next.moved(CameraTarget.Point(here)).copy(followedTo = here)
    }
    return next
}

/**
 * A saved trail is fitted again, as its epoch's first decision fits it. Anything else follows
 * "here", at street zoom whatever the operator zoomed to; with no "here" yet, the next one moves
 * the camera.
 */
private fun Fold.reset(): Fold =
    when (shown?.state) {
        TrailState.Saved -> {
            copy(following = false, fitPending = true).settled()
        }

        TrailState.Position, TrailState.Live, is TrailState.Empty, TrailState.Loading, null -> {
            val here = model.here?.let { LatLon(it.lat, it.lon) }
            if (here == null) {
                copy(following = true, followedTo = null)
            } else {
                copy(following = true, followedTo = here).moved(CameraTarget.Point(here, zoom = STREET_ZOOM))
            }
        }
    }

private fun Fold.moved(to: CameraTarget) = copy(camera = CameraMove(id = (camera?.id ?: 0L) + 1, to = to))

/** The bounds of every point the trail holds, or null while it holds none. */
private fun fit(trail: Trail): CameraTarget? {
    val points = (trail.closed + listOfNotNull(trail.open)).flatMap { it.points }
    if (points.isEmpty()) return null
    val southWest = LatLon(points.minOf { it.lat }, points.minOf { it.lon })
    val northEast = LatLon(points.maxOf { it.lat }, points.maxOf { it.lon })
    return if (southWest == northEast) CameraTarget.Point(southWest) else CameraTarget.Bounds(southWest, northEast)
}

private fun Fold.ui(bench: Boolean): MapUiState {
    // With no capture shown there is no trail to count or color.
    val capture = shown?.takeIf { it.state != TrailState.Position }
    return MapUiState(
        epoch = trail?.epoch ?: 0u,
        closed = trail?.closed.orEmpty(),
        open = trail?.open,
        here = model.here,
        following = following,
        camera = camera,
        resting = resting,
        basemap = basemap,
        title = shown?.title,
        totalAps = capture?.totalAps,
        legend = capture?.legend.orEmpty(),
        trail = shown?.state ?: TrailState.Loading,
        pinned = shown?.pinned ?: false,
        territoriesOn = territoriesOn,
        territory = territoryLines(model.territory),
        layersOpen = layersOpen,
        territoryTiles = territoryTiles(model.territory),
        selected =
            model.territory.selected?.let {
                SelectedCellBox(
                    outline = SelectedOutline(CellBounds(it.south, it.west, it.north, it.east), fromZoom = model.territory.drawZoom),
                    gang = it.gang,
                    countLine = it.countLine,
                )
            },
        zoomReadout = if (bench) resting?.let { zoomReadout(it.view.zoom, model.territory) } else null,
    )
}

/** The territories to draw, null while the overlay is off: the map then holds no source for them. */
private fun territoryTiles(territory: TerritoryModel): TerritoryTiles? =
    when (territory.state) {
        TerritoryState.OFF -> {
            null
        }

        TerritoryState.NEEDS_KEY,
        TerritoryState.FETCHING,
        TerritoryState.READY,
        TerritoryState.ZOOMED_OUT,
        TerritoryState.PARTLY_MISSING,
        -> {
            TerritoryTiles(territory.revision, territory.drawZoom, territory.mergeZoom, territory.tileMaxZoom.toInt())
        }
    }

/** The band by the model's boundaries, and the tap by its tap zoom and the core's rule, `taps_at`: no boundary is written in Kotlin. */
private fun zoomReadout(
    zoom: Double,
    territory: TerritoryModel,
) = ZoomReadout(
    zoom = zoom,
    band =
        when {
            !zoom.isFinite() || zoom < territory.drawZoom -> TerritoryBand.Hidden
            zoom < territory.mergeZoom -> TerritoryBand.Merged
            else -> TerritoryBand.Cells
        },
    taps = zoom.isFinite() && zoom >= territory.tapZoom,
)
