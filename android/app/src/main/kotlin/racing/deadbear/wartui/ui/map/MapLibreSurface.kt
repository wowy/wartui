package racing.deadbear.wartui.ui.map

import android.content.Context
import android.hardware.display.DisplayManager
import android.os.Handler
import android.os.Looper
import android.view.Display
import android.view.View
import androidx.compose.ui.graphics.toArgb
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import kotlinx.coroutines.CoroutineScope
import okhttp3.Call
import okhttp3.Dispatcher
import okhttp3.HttpUrl
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Response
import org.maplibre.android.MapLibre
import org.maplibre.android.camera.CameraPosition
import org.maplibre.android.camera.CameraUpdateFactory
import org.maplibre.android.geometry.LatLng
import org.maplibre.android.geometry.LatLngBounds
import org.maplibre.android.gestures.MoveGestureDetector
import org.maplibre.android.log.Logger
import org.maplibre.android.maps.MapLibreMap
import org.maplibre.android.maps.MapLibreMapOptions
import org.maplibre.android.maps.MapView
import org.maplibre.android.maps.Style
import org.maplibre.android.module.http.HttpRequestUtil
import org.maplibre.android.offline.OfflineManager
import org.maplibre.android.style.expressions.Expression
import org.maplibre.android.style.layers.CircleLayer
import org.maplibre.android.style.layers.FillLayer
import org.maplibre.android.style.layers.LineLayer
import org.maplibre.android.style.layers.Property
import org.maplibre.android.style.layers.PropertyFactory
import org.maplibre.android.style.sources.GeoJsonSource
import org.maplibre.android.tile.TileOperation
import racing.deadbear.wartui.BuildConfig
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.appcore.LogcatBenchLog
import racing.deadbear.wartui.appcore.LogcatLog
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.platform.map.KEEP_ROOM
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.ui.kit.Heat
import racing.deadbear.wartui.ui.theme.WartuiColors
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/**
 * [MapSurface] on MapLibre: the class that draws the map. With [MapLibreTerritories],
 * [MapLibreStreets], [MapLibreConnection] and [MapLibreSetup] it is the only code in the tab that names MapLibre.
 *
 * Loading a style drops every source and layer added at run time, so the surface keeps what it
 * was last given and draws all of it again on each style it loads. Calls made before a style has
 * loaded are kept the same way.
 *
 * The WDGWars territories sit under the trail and "here" ([MapLibreTerritories]). MapLibre asks for
 * their tiles as the view moves, and drops those that leave it, so a camera that moves calls
 * nothing here. [TerritorySwap] replaces them when their revision moves, its wait in [scope], and
 * MapLibre is held online while they are up ([OnlineHold]). Street tiles then fail with no network,
 * and [FailedStreets] has them asked for again as one returns, and for a minute after. With the
 * overlay off the style holds no source for the territories, so they take no memory.
 *
 * A tap reports its place through [onTap] and nothing more: the core finds the cell under it by
 * arithmetic, so no rendered feature is queried, and a layer's order or start zoom cannot change
 * which cell a tap names. A tap is no move, so it never stops the following. The selected cell's
 * outline sits above every cell's fill and outline and under the trail, and starts at the core's
 * draw boundary, so a pinch out hides it at once, before the rest clears the selection in the core.
 *
 * The camera waits until the map is ready and its view has a size: fitting bounds needs the view's
 * size, and a surface made on a return to the tab is given the operator's last view, and any newer
 * move, before its first layout. A waiting restore and a waiting move are held apart, so neither
 * drops the other, and the restore goes first: a point move keeps the zoom it restored. Of each,
 * only the latest is applied. Each rest is reported through [onCameraRest], except while the
 * camera still waits: until then the map rests at the world view it opens at, which is no view the
 * operator chose.
 *
 * A point is shown at street scale from that world view, and the operator's zoom stands after,
 * unless the move names a zoom. A fit stops at [FIT_ZOOM_MAX], so a short trail does not fill the
 * screen down to the curb.
 *
 * A bench build passes [bench], which times each frame MapLibre finishes and each parse of the
 * territories' tiles. Any other build passes null, and the surface registers nothing for it.
 */
class MapLibreSurface(
    context: Context,
    private val colors: WartuiColors,
    scope: CoroutineScope,
    private val onStyleLoaded: (Basemap) -> Unit,
    private val onDrag: () -> Unit,
    private val onCameraRest: (CameraView) -> Unit,
    private val onTap: (LatLon) -> Unit,
    private val bench: MapBench? = null,
) : MapSurface {
    private val density = context.resources.displayMetrics.density

    private val mapView: MapView

    /** The view to place in the layout. */
    val view: View
        get() = mapView

    private var map: MapLibreMap? = null
    private var style: Style? = null
    private var basemap: Basemap? = null

    /** Counts style loads, so a load a later one replaced draws nothing. */
    private var loads = 0
    private var closed: List<DrawnSegment> = emptyList()
    private var open: DrawnSegment? = null
    private var here: Here? = null
    private var selected: SelectedOutline? = null
    private val territories = MapLibreTerritories(colors, above = TERRITORY_SELECTED_LINE)
    private val swap = TerritorySwap(territories, scope)
    private val streets = MapLibreStreets()
    private val failedStreets = FailedStreets(streets, scope)

    /** The territories' source [bench] was last told of. */
    private var benched: Int? = null
    private var waitingRestore: CameraView? = null
    private var waitingMove: CameraTarget? = null
    private var awaitingLayout = false

    // The lifecycle steps forwarded to the view, so a release steps it down from where it is.
    private var started = false
    private var resumed = false

    /** Each frame's stats to [bench], in a bench build alone. */
    private val frames: MapView.OnDidFinishRenderingFrameWithStatsListener? =
        bench?.let { bench ->
            MapView.OnDidFinishRenderingFrameWithStatsListener { _, stats ->
                bench.frame(stats.encodingTime, stats.renderingTime, stats.numDrawCalls, stats.memBuffers)
            }
        }

    /**
     * The territories' tiles as they load, to [swap] and [bench]. It hears of every source's tiles, so
     * it tells the streets' by the source's id, and of theirs passes on the failures alone.
     */
    private val tiles =
        MapView.OnTileActionListener { op, x, y, z, wrap, overscaledZ, sourceId ->
            val source = MapLibreTerritories.sourceOf(sourceId)
            if (source == null) {
                if (op == TileOperation.Error) failedStreets.failed()
                return@OnTileActionListener
            }
            val step =
                when (op) {
                    TileOperation.RequestedFromCache, TileOperation.RequestedFromNetwork -> TileStep.Requested
                    TileOperation.StartParse -> TileStep.ParseStarted
                    TileOperation.EndParse -> TileStep.ParseEnded
                    TileOperation.Error -> TileStep.Failed
                    TileOperation.Cancelled -> TileStep.Canceled
                    TileOperation.LoadFromNetwork, TileOperation.LoadFromCache, TileOperation.NullOp, null -> null
                } ?: return@OnTileActionListener
            val tile = TileId(x, y, z, wrap, overscaledZ)
            swap.tile(source, step, tile)
            if (source == swap.newest) bench?.tile(step, tile)
        }

    /** Each frame's end to [swap] and [failedStreets], which drop it at once unless they wait for one. */
    private val finished =
        MapView.OnDidFinishRenderingFrameListener { fully, _, _ ->
            swap.frame(fully)
            failedStreets.frame()
        }

    init {
        MapLibreSetup.ensure(context)
        val options =
            MapLibreMapOptions
                .createFromAttributes(context)
                // A texture composes with Compose's layers as a surface view does not.
                .textureMode(true)
                // The tab draws the map data's attribution itself, as text that stays on screen.
                .attributionEnabled(false)
                .logoEnabled(false)
                .compassEnabled(false)
                .rotateGesturesEnabled(false)
                .tiltGesturesEnabled(false)
                .foregroundLoadColor(colors.ground.toArgb())
        mapView = MapView(context, options)
        mapView.onCreate(null)
        frames?.let(mapView::addOnDidFinishRenderingFrameListener)
        mapView.addOnTileActionListener(tiles)
        mapView.addOnDidFinishRenderingFrameListener(finished)
        bench?.let { bench ->
            val display = context.getSystemService(DisplayManager::class.java)?.getDisplay(Display.DEFAULT_DISPLAY)
            if (display != null) bench.display(display.refreshRate, display.supportedModes.map { it.refreshRate })
        }
        mapView.getMapAsync(::ready)
    }

    /** Forwards the screen's lifecycle to the map's view, which needs every step. */
    val lifecycle =
        LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> start()
                Lifecycle.Event.ON_RESUME -> resume()
                Lifecycle.Event.ON_PAUSE -> pause()
                Lifecycle.Event.ON_STOP -> stop()
                Lifecycle.Event.ON_CREATE, Lifecycle.Event.ON_DESTROY, Lifecycle.Event.ON_ANY -> Unit
            }
        }

    /** The view leaves the layout: step it down and destroy it. */
    fun release() {
        // A camera still waiting for a layout is dropped with the view.
        waitingRestore = null
        waitingMove = null
        frames?.let(mapView::removeOnDidFinishRenderingFrameListener)
        mapView.removeOnTileActionListener(tiles)
        mapView.removeOnDidFinishRenderingFrameListener(finished)
        // The style goes with the view, and a swap still waiting would reach for it.
        dropStyle()
        MapLibreSetup.dropOnline(this)
        bench?.released()
        pause()
        stop()
        mapView.onDestroy()
    }

    private fun start() {
        if (!started) mapView.onStart()
        started = true
    }

    private fun resume() {
        if (!resumed) mapView.onResume()
        resumed = true
    }

    private fun pause() {
        if (resumed) mapView.onPause()
        resumed = false
    }

    private fun stop() {
        if (started) mapView.onStop()
        started = false
    }

    private fun ready(ready: MapLibreMap) {
        map = ready
        ready.addOnMoveListener(
            object : MapLibreMap.OnMoveListener {
                override fun onMoveBegin(detector: MoveGestureDetector) = onDrag()

                override fun onMove(detector: MoveGestureDetector) = Unit

                override fun onMoveEnd(detector: MoveGestureDetector) = Unit
            },
        )
        ready.addOnMapClickListener { point ->
            // A tap on a world copy past the antimeridian reads as the same place on the first.
            val at = point.wrap()
            onTap(LatLon(at.latitude, at.longitude))
            // The map's own handling of the tap goes on.
            false
        }
        bench?.let { bench -> ready.addOnCameraMoveStartedListener { bench.moveStarted() } }
        ready.addOnCameraIdleListener {
            bench?.idle()
            drawGrid()
            rested()
        }
        basemap?.let(::load)
        applyCamera()
    }

    override fun setBasemap(basemap: Basemap) {
        this.basemap = basemap
        if (map != null) load(basemap)
    }

    override fun setClosed(segments: List<DrawnSegment>) {
        closed = segments
        source(TRAIL)?.setGeoJson(GeoJson.trail(segments))
    }

    override fun setOpen(segment: DrawnSegment?) {
        open = segment
        source(OPEN)?.setGeoJson(GeoJson.trail(listOfNotNull(segment)))
    }

    override fun setHere(here: Here?) {
        this.here = here
        source(HERE)?.setGeoJson(GeoJson.here(here))
    }

    override fun setTerritories(tiles: TerritoryTiles?) {
        if (tiles != null) {
            // Before the source, whose requests MapLibre would otherwise park with no network.
            MapLibreSetup.holdOnline(this, returned = failedStreets::returned)
        } else {
            MapLibreSetup.dropOnline(this)
            // Nothing tells this map of a network from here, so what failed is asked for now: with no
            // network MapLibre parks the requests, and sends them as one returns.
            failedStreets.askAgain()
        }
        swap.set(tiles)
        tellBench()
    }

    /** Tells [bench] of a new source for the territories, whose tiles are the ones it counts from here. */
    private fun tellBench() {
        val newest = swap.newest
        if (newest == benched) return
        benched = newest
        bench?.territories(drawn = newest != null)
    }

    override fun setSelected(outline: SelectedOutline?) {
        selected = outline
        val took = timed { source(TERRITORY_SELECTED)?.setGeoJson(GeoJson.cell(outline?.bounds)) }
        bench?.selectedSet(took)
        // With no style, the next load's layer takes the stored outline's zoom.
        if (outline != null) style?.getLayer(TERRITORY_SELECTED_LINE)?.minZoom = outline.fromZoom.toFloat()
    }

    override fun moveCamera(to: CameraTarget) {
        waitingMove = to
        applyCamera()
    }

    override fun restore(view: CameraView) {
        waitingRestore = view
        applyCamera()
    }

    /** Applies the waiting restore, then the waiting move, once the map is ready and laid out at a size. */
    private fun applyCamera() {
        if (waitingRestore == null && waitingMove == null) return
        val map = map ?: return
        if (mapView.width == 0 || mapView.height == 0) {
            if (!awaitingLayout) {
                awaitingLayout = true
                mapView.addOnLayoutChangeListener(
                    object : View.OnLayoutChangeListener {
                        override fun onLayoutChange(
                            view: View,
                            left: Int,
                            top: Int,
                            right: Int,
                            bottom: Int,
                            oldLeft: Int,
                            oldTop: Int,
                            oldRight: Int,
                            oldBottom: Int,
                        ) {
                            view.removeOnLayoutChangeListener(this)
                            awaitingLayout = false
                            // A layout at no size waits again for the next.
                            applyCamera()
                        }
                    },
                )
            }
            return
        }
        // Each is cleared as it is applied, so a rest the restore reports while the move still
        // waits is held back.
        waitingRestore?.let { view ->
            waitingRestore = null
            map.moveCamera(CameraUpdateFactory.newLatLngZoom(LatLng(view.center.lat, view.center.lon), view.zoom))
        }
        waitingMove?.let { to ->
            waitingMove = null
            move(map, to)
        }
    }

    /** Reports where the camera rests, unless a restore or a move still waits to be applied. */
    private fun rested() {
        if (waitingRestore != null || waitingMove != null) return
        val map = map ?: return
        val position = map.cameraPosition
        val target = position.target ?: return
        val bounds = map.projection.visibleRegion.latLngBounds
        onCameraRest(
            CameraView(
                center = LatLon(target.latitude, target.longitude),
                zoom = position.zoom,
                bounds =
                    ViewBounds(
                        south = bounds.latitudeSouth,
                        west = bounds.longitudeWest,
                        north = bounds.latitudeNorth,
                        east = bounds.longitudeEast,
                    ),
            ),
        )
    }

    private fun source(id: String): GeoJsonSource? = style?.getSourceAs(id)

    /** [block]'s time on the main thread in a bench build; without one it is run untimed, and the time is zero. */
    private fun timed(block: () -> Unit): Duration {
        val bench = bench ?: return Duration.ZERO.also { block() }
        return bench.time(block)
    }

    private fun load(basemap: Basemap) {
        val map = map ?: return
        val load = ++loads
        // The outgoing style's sources go with it: nothing is drawn until the next has loaded.
        dropStyle()
        map.setStyle(Style.Builder().fromUri(basemap.uri)) { loaded ->
            if (load != loads) return@setStyle
            // Added first, so it and every territory layer lie under the trail's.
            addSelected(loaded)
            addTrail(loaded)
            style = loaded
            territories.style = loaded
            streets.styleLoaded(map, loaded)
            swap.styleLoaded()
            tellBench()
            setClosed(closed)
            setOpen(open)
            setHere(here)
            setSelected(selected)
            drawGrid()
            onStyleLoaded(basemap)
        }
    }

    private fun dropStyle() {
        style = null
        swap.styleGone()
        territories.style = null
        failedStreets.styleGone()
        streets.styleGone()
    }

    /**
     * The selected cell's outline, in the warning color, which no gang's color can hide. Every
     * territory layer goes under it.
     */
    private fun addSelected(style: Style) {
        style.addSource(GeoJsonSource(TERRITORY_SELECTED, GeoJson.EMPTY))
        style.addLayer(
            LineLayer(TERRITORY_SELECTED_LINE, TERRITORY_SELECTED)
                .withProperties(
                    PropertyFactory.lineColor(colors.warning.toArgb()),
                    PropertyFactory.lineWidth(SELECTED_WIDTH),
                    PropertyFactory.lineJoin(Property.LINE_JOIN_ROUND),
                ).apply { minZoom = (selected?.fromZoom ?: NEVER_ZOOM).toFloat() },
        )
    }

    /** The trail's, the open segment's and "here"'s sources and layers, over the basemap's. */
    private fun addTrail(style: Style) {
        style.addSource(GeoJsonSource(TRAIL, GeoJson.EMPTY))
        style.addSource(GeoJsonSource(OPEN, GeoJson.EMPTY))
        style.addSource(GeoJsonSource(HERE, GeoJson.EMPTY))
        val hereColor = colors.notice.toArgb()
        style.addLayer(
            FillLayer(HERE_RING, HERE)
                .withFilter(Expression.eq(Expression.geometryType(), "Polygon"))
                .withProperties(
                    PropertyFactory.fillColor(hereColor),
                    PropertyFactory.fillOpacity(RING_OPACITY),
                    PropertyFactory.fillOutlineColor(hereColor),
                ),
        )
        style.addLayer(line(TRAIL, TRAIL))
        style.addLayer(line(OPEN, OPEN))
        style.addLayer(
            CircleLayer(HERE_DOT, HERE)
                .withFilter(Expression.eq(Expression.geometryType(), "Point"))
                .withProperties(
                    PropertyFactory.circleRadius(DOT_RADIUS),
                    PropertyFactory.circleColor(hereColor),
                    PropertyFactory.circleStrokeColor(colors.ground.toArgb()),
                    PropertyFactory.circleStrokeWidth(DOT_STROKE),
                ),
        )
    }

    /**
     * A trail line, colored by its features' heat. It is wide enough to read at arm's length,
     * and its round joins and caps let two segments meet cleanly.
     */
    private fun line(
        id: String,
        source: String,
    ): LineLayer {
        val stops = Heat.entries.map { Expression.stop(it.name, Expression.color(colors.heat(it).toArgb())) }
        return LineLayer(id, source).withProperties(
            PropertyFactory.lineColor(
                Expression.match(Expression.get(GeoJson.HEAT), Expression.color(colors.heat(Heat.Zero).toArgb()), *stops.toTypedArray()),
            ),
            PropertyFactory.lineWidth(
                Expression.interpolate(
                    Expression.exponential(LINE_BASE),
                    Expression.zoom(),
                    Expression.stop(LINE_ZOOM_LOW, LINE_WIDTH_LOW),
                    Expression.stop(LINE_ZOOM_HIGH, LINE_WIDTH_HIGH),
                ),
            ),
            PropertyFactory.lineJoin(Property.LINE_JOIN_ROUND),
            PropertyFactory.lineCap(Property.LINE_CAP_ROUND),
        )
    }

    /** The graticule for the view as it rests, on the grid style alone. */
    private fun drawGrid() {
        if (basemap != Basemap.Grid) return
        val map = map ?: return
        val grid = source(GRID) ?: return
        val bounds = map.projection.visibleRegion.latLngBounds
        grid.setGeoJson(
            graticule(
                southWest = LatLon(bounds.latitudeSouth, bounds.longitudeWest),
                northEast = LatLon(bounds.latitudeNorth, bounds.longitudeEast),
                zoom = map.cameraPosition.zoom,
            ),
        )
    }

    private fun move(
        map: MapLibreMap,
        to: CameraTarget,
    ) {
        when (to) {
            is CameraTarget.Point -> {
                val at = LatLng(to.at.lat, to.at.lon)
                // From the world view a map opens at with no view to restore, a point is shown at
                // street scale; after that, and after a restore, the operator's zoom stands.
                val zoom = to.zoom ?: STREET_ZOOM.takeIf { map.cameraPosition.zoom < STREET_ZOOM_MIN }
                val update =
                    if (zoom != null) {
                        CameraUpdateFactory.newLatLngZoom(at, zoom)
                    } else {
                        CameraUpdateFactory.newLatLng(at)
                    }
                map.easeCamera(update, EASE_MS)
            }

            is CameraTarget.Bounds -> {
                val bounds = LatLngBounds.from(to.northEast.lat, to.northEast.lon, to.southWest.lat, to.southWest.lon)
                val padding = (FIT_PADDING_DP * density).toInt()
                // MapLibre gives no camera for bounds it cannot fit: the camera stays where it is.
                val fit = map.getCameraForLatLngBounds(bounds, intArrayOf(padding, padding, padding, padding)) ?: return
                map.moveCamera(CameraUpdateFactory.newCameraPosition(CameraPosition.Builder(fit).zoom(fitZoom(fit.zoom)).build()))
            }

            is CameraTarget.Jump -> {
                val jump = bench?.jumping()
                map.moveCamera(CameraUpdateFactory.newLatLngZoom(LatLng(to.at.lat, to.at.lon), to.zoom))
                // MapLibre posts the jump's move start and idles to this queue as it moves, so this comes after them.
                if (jump != null) Handler(Looper.getMainLooper()).post { bench.jumped(jump) }
            }

            is CameraTarget.Sweep -> {
                to.from?.let { from -> map.moveCamera(CameraUpdateFactory.newLatLngZoom(LatLng(from.at.lat, from.at.lon), from.zoom)) }
                map.animateCamera(CameraUpdateFactory.zoomTo(to.toZoom), to.durationMs)
            }
        }
    }

    private companion object {
        const val TRAIL = "wartui-trail"
        const val OPEN = "wartui-trail-open"
        const val HERE = "wartui-here"
        const val HERE_RING = "wartui-here-ring"
        const val HERE_DOT = "wartui-here-dot"
        const val TERRITORY_SELECTED = "wartui-territory-selected"
        const val TERRITORY_SELECTED_LINE = "wartui-territory-selected-line"

        /** The grid style's own source, which the graticule fills (`assets/map/style-grid.json`). */
        const val GRID = "grid"

        const val RING_OPACITY = 0.15f

        /** The selected cell's outline: wide enough to find at a glance over its gang's fill. */
        const val SELECTED_WIDTH = 2.5f
        const val DOT_RADIUS = 7f
        const val DOT_STROKE = 2f
        const val LINE_BASE = 1.5f
        const val LINE_ZOOM_LOW = 10
        const val LINE_ZOOM_HIGH = 18
        const val LINE_WIDTH_LOW = 4f
        const val LINE_WIDTH_HIGH = 12f
        const val EASE_MS = 500
        const val FIT_PADDING_DP = 48
    }
}

/** The style each basemap loads; a streets keep downloads the streets' style's tiles. */
internal val Basemap.uri: String
    get() =
        when (this) {
            Basemap.Streets -> "asset://map/style-dark.json"
            Basemap.Grid -> "asset://map/style-grid.json"
        }

/** The Logcat tag map requests are logged under: `adb logcat -s wartui-map`. */
const val MAP_LOG_TAG = "wartui-map"

/**
 * MapLibre's process-wide setup, done once before the first map view or style loads: the cache's
 * size, which MapLibre reads before a style's first request, MapLibre's own log lines, and the
 * HTTP client every request goes through. Main thread only, as MapLibre's own setup is.
 *
 * The operator's cache size and error lines arrive through [configure] at each start and each
 * change, map or no map. They wait here until a map or a clear calls [ensure]: setting MapLibre up
 * loads its native library, which a start that never opens the map does not pay for. The cap
 * waits at 100 MB of saved streets and 50 MB of kept ones, the most a streets keep holds, so a
 * setup before the kept streets are measured evicts none of the saved ones.
 *
 * [onSetUp] hears once the setup is done, so the kept streets are read only once MapLibre runs.
 *
 * [dispatcher] runs every request to a real host, so a streets keep narrows its per-host limit to
 * the number OpenFreeMap's terms allow one download, and [restoreRequests] widens it again.
 *
 * The WDGWars territories' tiles are answered in the app ([calls]), through [territories]. MapLibre's
 * client outlives every map, so it asks for the reader at each tile and holds no core.
 */
internal object MapLibreSetup {
    /** The application, once MapLibre is set up. */
    private var app: Context? = null

    private var cacheBytes = MapCache.Mb100.bytes + KEEP_ROOM

    /**
     * Called on the main thread once MapLibre is set up, so what the phone holds of the kept
     * streets is read then: reading it earlier would set MapLibre up for nothing.
     */
    var onSetUp: (() -> Unit)? = null
    private var errorsLogged = false

    /**
     * Reads the territories' tiles, null until the app sets it. OkHttp's threads read it. A tile
     * asked for with no reader is one that could not be read, and MapLibre does not ask for it again
     * while it stays in view. The app sets the reader before any map is made.
     */
    @Volatile
    var territories: TerritoryTileReader? = null

    /** Null until MapLibre is set up, since every map sets it up first. */
    private var online: OnlineHold? = null

    /** The most requests in flight to one host, as MapLibre's own client allows. */
    private const val PER_HOST = 20

    /** How often [restoreRequests] checks whether MapLibre's cancels have arrived. */
    private val SETTLE_EVERY = 10.milliseconds

    /** The longest [restoreRequests] waits for them, against the 150–290 ms an emulator takes. */
    private val SETTLE_WITHIN = 5.seconds

    /** OkHttp's dispatcher for every map request that reaches the network. */
    private val dispatcher = Dispatcher().apply { maxRequestsPerHost = PER_HOST }

    fun ensure(context: Context) {
        if (app != null) return
        val app = context.applicationContext
        this.app = app
        // Before MapLibre's first line, which stays out of the log unless the operator asked.
        Logger.setVerbosity(verbosity())
        // Before the HTTP settings, whose user agent reads it.
        MapLibre.getInstance(app)
        applyLog()
        online = OnlineHold(MapLibreConnection(app))
        HttpRequestUtil.setOkHttpClient(calls())
        applyCache(app)
        onSetUp?.invoke()
    }

    /**
     * Holds MapLibre online for [holder], whatever Android says, until [dropOnline], and calls
     * [returned] at each network that comes meanwhile ([OnlineHold]).
     */
    fun holdOnline(
        holder: Any,
        returned: () -> Unit,
    ) {
        online?.hold(holder, returned)
    }

    fun dropOnline(holder: Any) {
        online?.drop(holder)
    }

    /** What MapLibre makes each request through: the territories' tiles from the core, the rest through [client]. */
    fun calls(): Call.Factory =
        TerritoryCalls(
            others = client(),
            reader = { z, x, y -> territories?.read(z, x, y) },
            log = LogcatLog(MAP_LOG_TAG),
            // A release ships a debug build, so only the bench flag keeps the bench's lines out of it.
            bench = if (BuildConfig.BENCH) LogcatBenchLog() else NoBenchLog,
        )

    /**
     * The client every request to a real host goes through, with [first] ahead of the app's own
     * interceptor: the emulator test's, which sends each request to a local server.
     */
    fun client(vararg first: Interceptor): OkHttpClient =
        OkHttpClient
            .Builder()
            .dispatcher(dispatcher)
            .apply { first.forEach(::addInterceptor) }
            .addInterceptor(MapRequestLog("wartui/${BuildConfig.VERSION_NAME}", LogcatLog(MAP_LOG_TAG)))
            .build()

    /** At most [perHost] requests in flight to one host, until [restoreRequests]. Any thread. */
    fun limitRequests(perHost: Int) {
        dispatcher.maxRequestsPerHost = perHost
    }

    /**
     * MapLibre's own limit again, once each call in [dispatcher] as it is called is canceled or
     * finished, or after [SETTLE_WITHIN]. Any thread. Called just after a keep's region is stopped.
     *
     * Running calls are in the snapshot too: MapLibre cancels one call at a time, and each cancel
     * frees a slot that a queued call not yet canceled takes, so a keep's call can still be live
     * after its queue is all canceled. It is a snapshot so that a map page's calls made meanwhile,
     * as the operator pans, do not hold it; a map page's calls in the snapshot just finish under
     * the narrow limit.
     */
    suspend fun restoreRequests() {
        val snapshot = dispatcher.queuedCalls() + dispatcher.runningCalls()
        awaitSettled(
            { snapshotSettled(snapshot, dispatcher.queuedCalls() + dispatcher.runningCalls()) { it.isCanceled() } },
            SETTLE_EVERY,
            SETTLE_WITHIN,
        )
        dispatcher.maxRequestsPerHost = PER_HOST
    }

    /** Keep [cacheBytes] and [errorsLogged] for the setup, and apply them at once if it is done. */
    fun configure(
        cacheBytes: Long,
        errorsLogged: Boolean,
    ) {
        this.cacheBytes = cacheBytes
        this.errorsLogged = errorsLogged
        val app = app ?: return
        applyLog()
        // A smaller cap evicts the oldest tiles at once.
        applyCache(app)
    }

    /**
     * MapLibre's lines reach the log only while the operator asks for its errors. Its error for a
     * failed tile names the tile's z/x/y, which says where the map looked, and a bug report's log
     * shows that only by the operator's choice; the `wartui-map` line names no tile. At
     * [Logger.ERROR] MapLibre's HTTP failure lines, which it logs at warning level and below, stay
     * out, so asking it to add a request's URL to them would add nothing.
     */
    private fun applyLog() {
        Logger.setVerbosity(verbosity())
        HttpRequestUtil.setLogEnabled(errorsLogged)
    }

    private fun verbosity(): Int = if (errorsLogged) Logger.ERROR else Logger.NONE

    private fun applyCache(app: Context) {
        OfflineManager.getInstance(app).setMaximumAmbientCacheSize(cacheBytes, null)
    }
}

/**
 * Names the app to the tile host, as OpenFreeMap asks, and logs one line for each request that
 * reaches the network: a request served from MapLibre's cache never reaches OkHttp. The line names
 * the kind and the host and never the path, whose `z/x/y` says where the map looked: a bug
 * report's log must not show where the phone was.
 */
class MapRequestLog(
    private val userAgent: String,
    private val log: AppLog,
) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        log.info("map request: ${kindOf(request.url)} from ${request.url.host}")
        return chain.proceed(request.newBuilder().header("User-Agent", userAgent).build())
    }
}

/** What a request fetches, from its path's shape alone. */
private fun kindOf(url: HttpUrl): String {
    val segments = url.pathSegments
    val last = segments.lastOrNull().orEmpty()
    return when {
        "fonts" in segments -> "glyphs"
        "sprites" in segments -> "sprite"
        TILE_SUFFIXES.any { last.endsWith(it) } -> "tile"
        else -> "metadata"
    }
}

private val TILE_SUFFIXES = listOf(".pbf", ".mvt", ".png", ".jpg", ".webp")
