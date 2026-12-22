package racing.deadbear.wartui.ui.map

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LocalLifecycleOwner
import racing.deadbear.wartui.BuildConfig
import racing.deadbear.wartui.R
import racing.deadbear.wartui.appcore.LogcatBenchLog
import racing.deadbear.wartui.core.EmptyWhy
import racing.deadbear.wartui.core.Heat
import racing.deadbear.wartui.core.HeatStep
import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.core.TerritoryBand
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.TrailState
import racing.deadbear.wartui.ui.NoTerritory
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.TerritoryLines
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.HeatLegend
import racing.deadbear.wartui.ui.kit.MapButton
import racing.deadbear.wartui.ui.kit.MapNote
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.theme.WartuiTheme
import java.util.Locale
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** The tags the emulator test finds the Map tab's nodes by. */
object MapTags {
    /** Set once the grid style has loaded: the map's native library runs and a style draws. */
    const val STYLE_GRID = "map-style-grid"

    /** Set once the street style has loaded. */
    const val STYLE_STREETS = "map-style-streets"
}

/** What the Map tab's taps do. */
class MapActions(
    val onRecenter: () -> Unit,
    val onDrag: () -> Unit,
    /** The operator tapped the map here. */
    val onTap: (LatLon) -> Unit,
    /** Return from the capture shown to the live map. */
    val onShowDefault: () -> Unit,
    /** The map has loaded a basemap's style. */
    val onStyleLoaded: (Basemap) -> Unit,
    /** The camera came to rest, after a gesture or a move. */
    val onCameraRest: (CameraView) -> Unit,
    /** LAYERS: open the layers sheet. */
    val onLayers: () -> Unit,
    /** The layers sheet was dismissed. */
    val onCloseLayers: () -> Unit,
    /** The layers sheet's WDGWars territories switch. */
    val onTerritories: (Boolean) -> Unit,
    /** The layers sheet's API KEYS: leave for the Settings tab's API keys page. */
    val onOpenKeys: () -> Unit,
)

/**
 * The Map tab, drawn from [state]: the capture's title and count over the map, the line that says
 * why there is no trail, LAYERS, the legend, and RE-CENTER. While a capture that is not running is
 * shown, LIVE VIEW beside RE-CENTER returns to the live map: the running capture, or with no scan
 * running the phone's position alone, which has no title, count or legend. The map is always
 * drawn, with "here" on it.
 *
 * The lines and LAYERS share the map's top edge in one row, the lines taking what LAYERS leaves,
 * so they never overlap on a narrow phone: the trail's line, then the WDGWars territories' line
 * under it when the map is zoomed out past them, part of the view has no data or the view holds
 * more than a read returns, then the box that names the tapped territory cell's gang and AP count.
 * The box sits under the lines, not over the cell: it never covers the outline the operator just
 * tapped.
 *
 * The street map's attribution sits in the map's bottom-left corner. The bench build's zoom readout
 * sits in its bottom-right, above the attribution's line, so a long attribution on a narrow phone
 * never runs under it.
 */
@Composable
fun MapScreen(
    state: MapUiState,
    actions: MapActions,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.fillMaxSize().padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Header(state)
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            TrailMap(
                state = state,
                onDrag = actions.onDrag,
                onTap = actions.onTap,
                onStyleLoaded = actions.onStyleLoaded,
                onCameraRest = actions.onCameraRest,
                modifier = Modifier.fillMaxSize(),
            )
            Row(
                modifier = Modifier.align(Alignment.TopStart).fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.Top,
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Told(state, Modifier.fillMaxWidth())
                    state.territory.mapLine?.let { TerritoryMapLine(it, Modifier.fillMaxWidth()) }
                    state.selected?.let { MapNote(title = it.gang, line = it.countLine, modifier = Modifier.fillMaxWidth()) }
                }
                MapButton(text = stringResource(R.string.map_layers), onClick = actions.onLayers)
            }
            Column(
                modifier = Modifier.align(Alignment.BottomStart).fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                state.zoomReadout?.let { ZoomLine(it, Modifier.align(Alignment.End)) }
                if (state.basemap == Basemap.Streets) MapCaption(stringResource(R.string.map_attribution))
            }
        }
        if (state.legend.isNotEmpty()) {
            HeatLegend(labels = state.legend.associate { it.heat.toKit() to it.label })
        }
        // The row takes its tallest button's height and each button fills it, so a label that
        // wraps on a narrow screen or at a large font scale does not leave the two uneven.
        Row(
            modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Min),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (state.pinned) {
                BlockButton(
                    text = stringResource(R.string.map_live_view),
                    onClick = actions.onShowDefault,
                    modifier = Modifier.weight(1f).fillMaxHeight(),
                )
            }
            BlockButton(
                text = stringResource(R.string.map_recenter),
                onClick = actions.onRecenter,
                modifier = Modifier.weight(1f).fillMaxHeight(),
                enabled = !state.following,
            )
        }
    }
    if (state.layersOpen) {
        MapLayersSheet(
            territoriesOn = state.territoriesOn,
            territory = state.territory,
            onTerritories = actions.onTerritories,
            onOpenKeys = actions.onOpenKeys,
            onDismiss = actions.onCloseLayers,
        )
    }
}

/** The title on the left and the count on the right; on a narrow screen the count wraps under, never cut. */
@Composable
private fun Header(state: MapUiState) {
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        state.title?.let { StatusLine(it, Modifier.padding(end = 16.dp)) }
        state.totalAps?.let {
            Text(text = stringResource(R.string.map_count, it.toLong()), color = WartuiTheme.colors.text, style = WartuiTheme.type.body)
        }
    }
}

/** One line over the map while the capture shown has no trail to draw, or no capture and no position is. */
@Composable
private fun Told(
    state: MapUiState,
    modifier: Modifier = Modifier,
) {
    val line =
        when (val trail = state.trail) {
            TrailState.Live, TrailState.Saved -> {
                return
            }

            TrailState.Position -> {
                if (state.here != null) return
                R.string.map_no_position to KitTone.Hint
            }

            TrailState.Loading -> {
                R.string.map_loading to KitTone.Hint
            }

            is TrailState.Empty -> {
                when (trail.v1) {
                    EmptyWhy.NO_POSITIONED_ROW -> R.string.map_no_positioned_row to KitTone.Warning
                    EmptyWhy.UNREADABLE -> R.string.map_unreadable to KitTone.Fault
                }
            }
        }
    Box(modifier = modifier.background(WartuiTheme.colors.raised).padding(12.dp)) {
        StatusLine(text = stringResource(line.first), tone = line.second, maxLines = Int.MAX_VALUE)
    }
}

/** The core's line for the territories over the map, as given: the core words it. */
@Composable
private fun TerritoryMapLine(
    line: TextLine,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.background(WartuiTheme.colors.raised).padding(12.dp)) {
        StatusLine(line, maxLines = Int.MAX_VALUE)
    }
}

/** A small line on the map's ground, in the hint's color: the attribution, and the bench build's readout. */
@Composable
private fun MapCaption(
    text: String,
    modifier: Modifier = Modifier,
) {
    Text(
        text = text,
        modifier = modifier.background(WartuiTheme.colors.ground).padding(horizontal = 4.dp, vertical = 2.dp),
        color = WartuiTheme.colors.hint,
        style = WartuiTheme.type.small,
    )
}

/**
 * The bench build's zoom readout. Its words are a bench's diagnostics, not an operator's line. The
 * zoom is formatted in the root locale, so a bench's notes read the same from any phone.
 */
@Composable
private fun ZoomLine(
    readout: ZoomReadout,
    modifier: Modifier = Modifier,
) {
    val band =
        when (readout.band) {
            TerritoryBand.CELLS -> R.string.map_bench_cells
            TerritoryBand.MERGED -> R.string.map_bench_merged
            TerritoryBand.HIDDEN -> R.string.map_bench_hidden
        }
    val zoom = String.format(Locale.ROOT, "%.2f", readout.zoom)
    val line = if (readout.taps) R.string.map_bench_zoom_tap else R.string.map_bench_zoom
    MapCaption(stringResource(line, zoom, stringResource(band)), modifier)
}

/**
 * The map itself, a [MapLibreSurface] made for this composition and destroyed with it, which
 * [MapBinder] brings up to [state] after each composition. The surface reports each rest through
 * [onCameraRest], so the next one opens where this one was left, and each tap's place through
 * [onTap]. A preview has no map, so it draws the
 * ground.
 */
@Composable
private fun TrailMap(
    state: MapUiState,
    onDrag: () -> Unit,
    onTap: (LatLon) -> Unit,
    onStyleLoaded: (Basemap) -> Unit,
    onCameraRest: (CameraView) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (LocalInspectionMode.current) {
        Box(modifier = modifier.background(WartuiTheme.colors.ground))
        return
    }
    val context = LocalContext.current
    val colors = WartuiTheme.colors
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val drag by rememberUpdatedState(onDrag)
    val tap by rememberUpdatedState(onTap)
    val styleLoaded by rememberUpdatedState(onStyleLoaded)
    val cameraRest by rememberUpdatedState(onCameraRest)
    var loaded by remember { mutableStateOf<Basemap?>(null) }
    val surface =
        remember {
            MapLibreSurface(
                context,
                colors,
                onStyleLoaded = {
                    loaded = it
                    styleLoaded(it)
                },
                onDrag = { drag() },
                onCameraRest = { cameraRest(it) },
                onTap = { tap(it) },
                // A release ships a debug build, so only the bench flag keeps this out of it.
                bench = if (BuildConfig.BENCH) MapBench(LogcatBenchLog()) else null,
            )
        }
    val binder = remember { MapBinder() }
    DisposableEffect(surface) { onDispose { surface.release() } }
    // Declared after the release, so it is removed first.
    DisposableEffect(lifecycle, surface) {
        lifecycle.addObserver(surface.lifecycle)
        onDispose { lifecycle.removeObserver(surface.lifecycle) }
    }
    SideEffect { binder.bind(state, surface) }
    val tag =
        when (loaded) {
            Basemap.Streets -> Modifier.testTag(MapTags.STYLE_STREETS)
            Basemap.Grid -> Modifier.testTag(MapTags.STYLE_GRID)
            null -> Modifier
        }
    Box(modifier = modifier.then(tag)) {
        AndroidView(factory = { surface.view }, modifier = Modifier.fillMaxSize())
    }
}

@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun MapScreenPreview() {
    PinnedMapPreview()
}

/** LIVE VIEW wraps to two lines here; RE-CENTER beside it takes the same height and shrinks to stay on one. */
@Preview(widthDp = 320, heightDp = 640)
@Composable
private fun MapScreenNarrowPreview() {
    PinnedMapPreview()
}

/** At a large font, RE-CENTER shrinks further rather than break at its hyphen. */
@Preview(widthDp = 320, heightDp = 640, fontScale = 1.3f)
@Composable
private fun MapScreenNarrowLargeFontPreview() {
    PinnedMapPreview()
}

@Composable
private fun PinnedMapPreview() {
    PreviewFrame {
        MapScreen(
            state =
                MapUiState(
                    epoch = 1u,
                    title = TextLine("2026-12-06 09:14", Tone.TEXT),
                    totalAps = 12_204UL,
                    legend =
                        listOf(
                            HeatStep(Heat.ZERO, "0"),
                            HeatStep(Heat.FEW, "1-9"),
                            HeatStep(Heat.SEVERAL, "10-29"),
                            HeatStep(Heat.MANY, "30-79"),
                            HeatStep(Heat.DENSE, "80+"),
                        ),
                    trail = TrailState.Saved,
                    pinned = true,
                ),
            actions = NoMapActions,
            modifier = Modifier.weight(1f),
        )
    }
}

/** The live map with no scan running, following the phone: no title, count, legend or line. */
@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun MapScreenPositionPreview() {
    PositionMapPreview(here = Here(0.5, 0.5, 5.0))
}

/** The live map before the phone's first position: the line over the map shares the top edge with LAYERS. */
@Preview(widthDp = 320, heightDp = 640)
@Composable
private fun MapScreenNoPositionNarrowPreview() {
    PositionMapPreview(here = null)
}

@Composable
private fun PositionMapPreview(here: Here?) {
    PreviewFrame {
        MapScreen(
            state = MapUiState(epoch = 1u, here = here, following = true, trail = TrailState.Position),
            actions = NoMapActions,
            modifier = Modifier.weight(1f),
        )
    }
}

/** Zoomed out past the territories: the core's line says to zoom in, under nothing else. */
@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun MapScreenTerritoryZoomInPreview() {
    TerritoryMapPreview(
        territory = NoTerritory.copy(mapLine = TextLine("zoom in to see WDGWars territories", Tone.HINT)),
        trail = TrailState.Live,
    )
}

/** Part of the view has no territory data, so the map draws none there and says so. */
@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun MapScreenTerritoryPartlyMissingPreview() {
    TerritoryMapPreview(
        territory = NoTerritory.copy(mapLine = TextLine("no WDGWars territory data for part of the view", Tone.WARNING)),
        trail = TrailState.Live,
    )
}

/** The view holds more cells than a read returns, so the map draws none and the core's line says to zoom in. */
@Preview(widthDp = 320, heightDp = 640)
@Composable
private fun MapScreenTerritoryTooManyNarrowPreview() {
    TerritoryMapPreview(
        territory = NoTerritory.copy(mapLine = TextLine("too many WDGWars territories in view: zoom in", Tone.HINT)),
        trail = TrailState.Live,
    )
}

/** No position and zoomed out: the territories' line sits under the trail's, both beside LAYERS. */
@Preview(widthDp = 320, heightDp = 640)
@Composable
private fun MapScreenNoPositionTerritoryNarrowPreview() {
    TerritoryMapPreview(
        territory = NoTerritory.copy(mapLine = TextLine("zoom in to see WDGWars territories", Tone.HINT)),
        trail = TrailState.Position,
    )
}

/** A tapped cell's gang and AP count, in a box under the map's lines. */
@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun MapScreenSelectedCellPreview() {
    SelectedCellPreview(gang = "Synthetic Gang", countLine = "12 APs")
}

@Preview(widthDp = 320, heightDp = 640)
@Composable
private fun MapScreenSelectedCellNarrowPreview() {
    SelectedCellPreview(gang = "Synthetic Gang", countLine = "12 APs")
}

/** A gang name of 47 characters wraps whole, beside LAYERS. */
@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun MapScreenSelectedCellLongNamePreview() {
    SelectedCellPreview(gang = LONG_GANG, countLine = "1 AP")
}

@Preview(widthDp = 320, heightDp = 640)
@Composable
private fun MapScreenSelectedCellLongNameNarrowPreview() {
    SelectedCellPreview(gang = LONG_GANG, countLine = "1 AP")
}

/** A synthetic gang name of 47 characters, as long a name as a preview needs to wrap. */
private const val LONG_GANG = "The Very Long Synthetic Gang Name Used In Tests"

@Composable
private fun SelectedCellPreview(
    gang: String,
    countLine: String,
) {
    PreviewFrame {
        MapScreen(
            state =
                MapUiState(
                    epoch = 1u,
                    title = TextLine("running", Tone.TEXT),
                    totalAps = 0UL,
                    trail = TrailState.Live,
                    selected = SelectedCellBox(SelectedOutline(CellBounds(0.5, 0.5, 0.505, 0.51), fromZoom = 6.0), gang, countLine),
                ),
            actions = NoMapActions,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun TerritoryMapPreview(
    territory: TerritoryLines,
    trail: TrailState,
) {
    PreviewFrame {
        MapScreen(
            state =
                MapUiState(
                    epoch = 1u,
                    title = TextLine("running", Tone.TEXT).takeIf { trail == TrailState.Live },
                    totalAps = 0UL.takeIf { trail == TrailState.Live },
                    trail = trail,
                    territory = territory,
                ),
            actions = NoMapActions,
            modifier = Modifier.weight(1f),
        )
    }
}

/** The bench build's readout, beside the street map's attribution, on a narrow phone. */
@Preview(widthDp = 320, heightDp = 640)
@Composable
private fun MapScreenBenchZoomNarrowPreview() {
    PreviewFrame {
        MapScreen(
            state =
                MapUiState(
                    epoch = 1u,
                    title = TextLine("running", Tone.TEXT),
                    totalAps = 0UL,
                    trail = TrailState.Live,
                    basemap = Basemap.Streets,
                    territory = NoTerritory.copy(mapLine = TextLine("zoom in to see WDGWars territories", Tone.HINT)),
                    zoomReadout = ZoomReadout(zoom = 9.4567, band = TerritoryBand.MERGED, taps = true),
                ),
            actions = NoMapActions,
            modifier = Modifier.weight(1f),
        )
    }
}

private val NoMapActions =
    MapActions(
        onRecenter = {},
        onDrag = {},
        onTap = {},
        onShowDefault = {},
        onStyleLoaded = {},
        onCameraRest = {},
        onLayers = {},
        onCloseLayers = {},
        onTerritories = {},
        onOpenKeys = {},
    )
