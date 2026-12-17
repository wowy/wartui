package racing.deadbear.wartui.ui.settings

import androidx.activity.compose.LocalActivity
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.KeepChoice
import racing.deadbear.wartui.core.KeepProgress
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.keepLines
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.Choice
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.SegmentedChoice
import racing.deadbear.wartui.ui.kit.StepperRow
import racing.deadbear.wartui.ui.kit.SwitchRow
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.territoryLines
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** What the map page's taps call, each the ViewModel's action. */
data class MapPageActions(
    val onStreets: (Boolean) -> Unit,
    val onCache: (MapCache) -> Unit,
    val onClear: () -> Unit,
    val onErrors: (Boolean) -> Unit,
    val onTerritories: (Boolean) -> Unit,
    val onRefreshAfter: (RefreshAge) -> Unit,
    val onCancelFetch: () -> Unit,
    val onOpenKeys: () -> Unit,
    val onKeepRadius: (KeepRadius) -> Unit,
    val onRefreshKept: () -> Unit,
    val onCancelKeep: () -> Unit,
    val onKeepShown: (Boolean) -> Unit,
)

/**
 * The map page: streets on the map, how much of them the phone keeps, their size now with CLEAR,
 * MapLibre's error lines, and the WDGWars territories box. Every row is a phone preference and
 * takes effect at once.
 *
 * CLEAR asks nothing first: with streets on, the cache fills again from OpenFreeMap as the map is
 * used. With streets off the cache is already empty, and CLEAR still runs and reads 0 MB. The
 * page draws no notice of its own when a clear ends: the size changes, and notices are the app
 * core's.
 *
 * The territories box holds the switch, refresh after, and what [territory] says: the data's
 * age, what is in the way, and CANCEL while a fetch runs. Refresh after shows with the switch off
 * too, so it can be set before the map asks for anything.
 *
 * Keep for offline follows, while the overlay is on and a key is set: how far around the phone,
 * and REFRESH, which asks the core to keep that circle, or CANCEL while it runs. Its distances,
 * its progress and how it ended are the core's words. It is the overlay's only REFRESH: the map's
 * view asks again on its own as its tiles pass refresh after. While it is on screen the page says
 * so through `onKeepShown`, since REFRESH centers on the phone's fix and the core wants location
 * only while something needs it.
 */
@Composable
fun MapPage(
    prefs: PhonePrefsState?,
    page: MapPageState,
    territory: TerritoryModel,
    actions: MapPageActions,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // Until the saved values are read, the rows show the defaults, dim, and take no tap.
    val shown = prefs ?: PhonePrefsState()
    val loaded = prefs != null
    SettingsPage(title = stringResource(R.string.map_title), onBack = onBack, modifier = modifier) {
        SwitchRow(
            label = stringResource(R.string.settings_streets),
            on = shown.streetsOnMap,
            onToggle = actions.onStreets,
            enabled = loaded,
        )
        Summary(R.string.settings_streets_summary)
        SegmentedChoice(
            label = stringResource(R.string.map_cache),
            options = MapCache.entries.map { Choice(it, stringResource(it.label())) },
            chosen = shown.mapCache,
            onChoose = actions.onCache,
            enabled = loaded,
        )
        Summary(R.string.map_cache_summary)
        page.saved?.let { bytes ->
            val tenths = savedTenths(bytes)
            Text(
                text =
                    if (tenths == 0L) {
                        stringResource(R.string.map_saved_none)
                    } else {
                        stringResource(R.string.map_saved, tenths / 10.0)
                    },
                color = WartuiTheme.colors.text,
                style = WartuiTheme.type.body,
            )
        }
        BlockButton(text = stringResource(R.string.map_clear), onClick = actions.onClear, enabled = !page.clearing)
        SwitchRow(
            label = stringResource(R.string.map_errors),
            on = shown.mapErrorsLogged,
            onToggle = actions.onErrors,
            modifier = Modifier.padding(top = 8.dp),
            enabled = loaded,
        )
        Summary(R.string.map_errors_summary)
        TerritoryBox(shown, loaded, territory, actions, Modifier.padding(top = 8.dp))
    }
}

@Composable
private fun TerritoryBox(
    prefs: PhonePrefsState,
    loaded: Boolean,
    territory: TerritoryModel,
    actions: MapPageActions,
    modifier: Modifier = Modifier,
) {
    val lines = territoryLines(territory)
    TitledBox(title = stringResource(R.string.map_territories), modifier = modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            SwitchRow(
                label = stringResource(R.string.map_territories_switch),
                on = prefs.territoriesShown,
                onToggle = actions.onTerritories,
                enabled = loaded,
            )
            Summary(R.string.map_territories_summary)
            val refresh = prefs.territoryRefresh
            // Until the saved values are read, neither arrow takes a tap.
            StepperRow(
                label = stringResource(R.string.map_refresh_after),
                value = stringResource(refresh.label()),
                onDecrease = { refresh.shorter()?.let(actions.onRefreshAfter) },
                onIncrease = { refresh.longer()?.let(actions.onRefreshAfter) },
                canDecrease = loaded && refresh.shorter() != null,
                canIncrease = loaded && refresh.longer() != null,
            )
            Summary(R.string.map_refresh_summary)
            lines.age?.let { StatusLine(it) }
            lines.lines.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
            if (lines.offersKeys) {
                BlockButton(text = stringResource(R.string.map_territories_keys), onClick = actions.onOpenKeys)
            }
            if (lines.offersCancel) {
                BlockButton(text = stringResource(R.string.map_territories_cancel), onClick = actions.onCancelFetch)
            }
            KeepForOffline(prefs, loaded, territory, actions)
        }
    }
}

@Composable
private fun KeepForOffline(
    prefs: PhonePrefsState,
    loaded: Boolean,
    territory: TerritoryModel,
    actions: MapPageActions,
) {
    val keep = keepLines(territory)
    if (!keep.offered) return
    KeepShownEffect(actions.onKeepShown)
    SegmentedChoice(
        label = stringResource(R.string.map_keep),
        options = territory.keepRadii.map { Choice(it.radius, it.label) },
        chosen = prefs.keepRadius,
        onChoose = actions.onKeepRadius,
        modifier = Modifier.padding(top = 8.dp),
        enabled = loaded,
    )
    Summary(R.string.map_keep_summary)
    if (keep.offersRefresh) {
        BlockButton(text = stringResource(R.string.map_keep_refresh), onClick = actions.onRefreshKept, enabled = loaded)
    }
    if (keep.offersCancel) {
        BlockButton(text = stringResource(R.string.map_territories_cancel), onClick = actions.onCancelKeep)
    }
    keep.lines.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
}

/**
 * Tells [onShown] while keep for offline is on screen: as it enters composition on a started
 * screen, and again as the app returns; false as it leaves, by the overlay going off, the key
 * being cleared or the page closing, and as the app goes to the background. Tying it to the
 * part's composition rather than the page's route ends it however the part leaves.
 */
@Composable
private fun KeepShownEffect(onShown: (Boolean) -> Unit) {
    val shown by rememberUpdatedState(onShown)
    // A rotation stops the activity and disposes this part, but it stays on screen.
    val activity = LocalActivity.current
    val leaving = { activity?.isChangingConfigurations != true }
    // ON_START also comes as the part enters composition on a started screen.
    LifecycleEventEffect(Lifecycle.Event.ON_START) { shown(true) }
    DisposableEffect(Unit) { onDispose { if (leaving()) shown(false) } }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { if (leaving()) shown(false) }
}

/** Refresh after's steps, shortest first. */
internal val RefreshSteps =
    listOf(
        RefreshAge.HALF_HOUR,
        RefreshAge.ONE_HOUR,
        RefreshAge.TWO_HOURS,
        RefreshAge.THREE_HOURS,
        RefreshAge.SIX_HOURS,
        RefreshAge.TWELVE_HOURS,
        RefreshAge.ONE_DAY,
    )

/** The next step down, or null at the shortest. */
internal fun RefreshAge.shorter(): RefreshAge? = RefreshSteps.getOrNull(RefreshSteps.indexOf(this) - 1)

/** The next step up, or null at the longest. */
internal fun RefreshAge.longer(): RefreshAge? = RefreshSteps.indexOf(this).takeIf { it >= 0 }?.let { RefreshSteps.getOrNull(it + 1) }

@StringRes
internal fun RefreshAge.label(): Int =
    when (this) {
        RefreshAge.HALF_HOUR -> R.string.map_refresh_30m
        RefreshAge.ONE_HOUR -> R.string.map_refresh_1h
        RefreshAge.TWO_HOURS -> R.string.map_refresh_2h
        RefreshAge.THREE_HOURS -> R.string.map_refresh_3h
        RefreshAge.SIX_HOURS -> R.string.map_refresh_6h
        RefreshAge.TWELVE_HOURS -> R.string.map_refresh_12h
        RefreshAge.ONE_DAY -> R.string.map_refresh_24h
    }

/** [bytes] in tenths of a megabyte, rounded to the nearest, a megabyte counted as MapLibre's cap is. */
internal fun savedTenths(bytes: Long): Long = (bytes * 10 + MIB / 2) / MIB

private const val MIB = 1024L * 1024

@Composable
private fun Summary(
    @StringRes text: Int,
) {
    Text(text = stringResource(text), color = WartuiTheme.colors.hint, style = WartuiTheme.type.small)
}

@StringRes
private fun MapCache.label(): Int =
    when (this) {
        MapCache.Mb50 -> R.string.map_cache_50
        MapCache.Mb100 -> R.string.map_cache_100
        MapCache.Mb200 -> R.string.map_cache_200
    }

private val NoMapActions =
    MapPageActions(
        onStreets = {},
        onCache = {},
        onClear = {},
        onErrors = {},
        onTerritories = {},
        onRefreshAfter = {},
        onCancelFetch = {},
        onOpenKeys = {},
        onKeepRadius = {},
        onRefreshKept = {},
        onCancelKeep = {},
        onKeepShown = {},
    )

/** A preview's territory model in [state]. The lines are sample text, not the core's wording. */
internal fun sampleTerritory(
    state: TerritoryState,
    line: TextLine? = null,
    told: TextLine? = null,
    age: TextLine? = null,
    keepRadii: List<KeepChoice> = SampleRadii,
    keepProgress: KeepProgress? = null,
    keepTold: TextLine? = null,
    stored: TextLine? = null,
) = TerritoryModel(
    state = state,
    age = age,
    drawZoom = 6.0,
    mergeZoom = 6.0,
    tapZoom = 6.0,
    revision = 0UL,
    line = line,
    told = told,
    selected = null,
    keepRadii = keepRadii,
    keepProgress = keepProgress,
    keepTold = keepTold,
    stored = stored,
)

private val SampleRadii =
    listOf(
        KeepChoice(KeepRadius.SMALL, "50 mi"),
        KeepChoice(KeepRadius.MEDIUM, "100 mi"),
        KeepChoice(KeepRadius.LARGE, "250 mi"),
    )

private val TerritoryOff = sampleTerritory(TerritoryState.OFF)

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPagePreview() {
    PreviewFrame {
        MapPage(
            prefs = PhonePrefsState(),
            page = MapPageState(saved = 13_002_342),
            territory = TerritoryOff,
            actions = NoMapActions,
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageClearingPreview() {
    PreviewFrame {
        MapPage(
            prefs = PhonePrefsState(streetsOnMap = false, mapCache = MapCache.Mb200, mapErrorsLogged = true),
            page = MapPageState(saved = 0, clearing = true),
            territory = TerritoryOff,
            actions = NoMapActions,
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageUnreadPreview() {
    PreviewFrame {
        MapPage(prefs = null, page = MapPageState(), territory = TerritoryOff, actions = NoMapActions, onBack = {})
    }
}

@Composable
private fun TerritoryPreview(
    territory: TerritoryModel,
    prefs: PhonePrefsState = PhonePrefsState(territoriesShown = true),
) {
    PreviewFrame {
        MapPage(prefs = prefs, page = MapPageState(saved = 13_002_342), territory = territory, actions = NoMapActions, onBack = {})
    }
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageNoKeyPreview() {
    TerritoryPreview(sampleTerritory(TerritoryState.NEEDS_KEY, line = TextLine("a WDGWars key is needed", Tone.WARNING)))
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageFetchingPreview() {
    TerritoryPreview(
        sampleTerritory(
            TerritoryState.FETCHING,
            line = TextLine("fetching WDGWars territories", Tone.HINT),
            age = TextLine("40 min old", Tone.HINT),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageReadyPreview() {
    TerritoryPreview(
        sampleTerritory(TerritoryState.READY, age = TextLine("5 h old", Tone.WARNING)),
        prefs = PhonePrefsState(territoriesShown = true, territoryRefresh = RefreshAge.HALF_HOUR),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPagePartlyMissingPreview() {
    TerritoryPreview(
        sampleTerritory(
            TerritoryState.PARTLY_MISSING,
            line = TextLine("no WDGWars territory data for part of the view", Tone.WARNING),
            told = TextLine("the WDGWars territory data could not be saved", Tone.FAULT),
            age = TextLine("2 h old", Tone.HINT),
        ),
        prefs = PhonePrefsState(territoriesShown = true, territoryRefresh = RefreshAge.ONE_DAY),
    )
}

private val SampleStored = TextLine("3,120 cells stored, the oldest 2 h old", Tone.HINT)

/** The overlay on and ready, with keep for offline's [keepProgress] and [keepTold]. */
@Composable
private fun KeepPreview(
    keepProgress: KeepProgress? = null,
    keepTold: TextLine? = null,
) {
    TerritoryPreview(
        sampleTerritory(
            TerritoryState.READY,
            age = TextLine("40 min old", Tone.HINT),
            keepProgress = keepProgress,
            keepTold = keepTold,
            stored = SampleStored,
        ),
        prefs = PhonePrefsState(territoriesShown = true, keepRadius = KeepRadius.MEDIUM),
    )
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepIdlePreview() {
    KeepPreview()
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepStartingPreview() {
    KeepPreview(keepProgress = KeepProgress(on = 0u, of = 0u, line = "starting"))
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepLocatingPreview() {
    KeepPreview(
        keepProgress = KeepProgress(on = 0u, of = 0u, line = "waiting for a position: the phone's location is off"),
    )
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepRunningPreview() {
    KeepPreview(keepProgress = KeepProgress(on = 2u, of = 5u, line = "2 of 5"))
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepRefreshedPreview() {
    KeepPreview(keepTold = TextLine("refreshed 3,120 cells within 100 mi", Tone.OK))
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepCanceledPreview() {
    KeepPreview(keepTold = TextLine("refreshing the territories for offline use was canceled", Tone.HINT))
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepFailedPreview() {
    KeepPreview(keepTold = TextLine("the WDGWars territory data could not be saved", Tone.FAULT))
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun MapPageKeepNoPositionPreview() {
    KeepPreview(
        keepTold =
            TextLine(
                "no position within 2 minutes to refresh the territories around; try again under open sky",
                Tone.WARNING,
            ),
    )
}
