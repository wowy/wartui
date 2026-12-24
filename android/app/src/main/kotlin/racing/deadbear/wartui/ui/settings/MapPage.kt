package racing.deadbear.wartui.ui.settings

import androidx.activity.compose.LocalActivity
import androidx.annotation.StringRes
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.role
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.KeepChoice
import racing.deadbear.wartui.core.KeepProgress
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.StreetsArea
import racing.deadbear.wartui.core.StreetsChoice
import racing.deadbear.wartui.core.StreetsKeepModel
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
import racing.deadbear.wartui.ui.streetsEstimate
import racing.deadbear.wartui.ui.streetsKeepLines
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
    val onStreetsKeepRadius: (KeepRadius) -> Unit,
    val onRefreshStreets: () -> Unit,
    val onCancelStreets: () -> Unit,
    val onStreetsKeepShown: (Boolean) -> Unit,
    val onRemoveArea: (StreetsArea) -> Unit,
    val onConfirmRemove: () -> Unit,
    val onCancelRemove: () -> Unit,
)

/**
 * The map page: streets on the map, how much of them the phone keeps, their size now with CLEAR,
 * the streets' save for offline, MapLibre's error lines, and the WDGWars territories box. Every row
 * is a phone preference and takes effect at once.
 *
 * CLEAR asks nothing first: with streets on, the cache fills again from OpenFreeMap as the map is
 * used. With streets off the cache is already empty, and CLEAR still runs and reads 0 MB. The
 * page draws no notice of its own when a clear ends: the size changes, and notices are the app
 * core's. Its size counts the kept streets too, which CLEAR deletes with the saved ones.
 *
 * The streets' save for offline follows CLEAR, while the streets are on: how far around the
 * phone, what a keep there takes and does to the areas kept, and REFRESH, which asks the core to
 * keep the streets there, or CANCEL while one waits or runs. Under them come the areas' total and
 * a row for each area with REMOVE, which asks first, as [MapPageState.removeConfirm] says, and
 * takes no tap while a keep waits or runs. While a removal runs ([MapPageState.removing]) REFRESH
 * and every REMOVE take none. Its distances, its estimates, its progress, how it
 * ended and each area's line are the core's words. It is apart from the territories' keep: another
 * site, other limits, and a radius of its own.
 *
 * The territories box holds the switch, refresh after, and what [territory] says: the data's
 * age, what is in the way, and CANCEL while a fetch runs. Refresh after shows with the switch off
 * too, so it can be set before the map asks for anything.
 *
 * Save for offline follows, while the overlay is on and a key is set: how far around the phone,
 * and REFRESH, which asks the core to keep that circle, or CANCEL while it runs. Its distances,
 * its progress and how it ended are the core's words. It is the overlay's only REFRESH: the map's
 * view asks again on its own as its tiles pass refresh after. While either save for offline is on
 * screen the page says so, through `onKeepShown` or `onStreetsKeepShown`, since its REFRESH
 * centers on the phone's fix and the core wants location only while something needs it.
 */
@Composable
fun MapPage(
    prefs: PhonePrefsState?,
    page: MapPageState,
    territory: TerritoryModel,
    streets: StreetsKeepModel,
    actions: MapPageActions,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // Until the saved values are read, the rows show the defaults, dim, and take no tap.
    val shown = prefs ?: PhonePrefsState()
    val loaded = prefs != null
    Box(modifier = modifier.fillMaxSize()) {
        MapPageBody(shown, loaded, page, territory, streets, actions, onBack)
        page.removeConfirm?.let { area ->
            DestructiveConfirm(
                line = stringResource(R.string.map_streets_remove_confirm),
                onYes = actions.onConfirmRemove,
                onNo = actions.onCancelRemove,
                modifier = Modifier.align(Alignment.BottomCenter),
            ) { StatusLine(area.line, maxLines = Int.MAX_VALUE) }
        }
    }
}

@Composable
private fun MapPageBody(
    shown: PhonePrefsState,
    loaded: Boolean,
    page: MapPageState,
    territory: TerritoryModel,
    streets: StreetsKeepModel,
    actions: MapPageActions,
    onBack: () -> Unit,
) {
    SettingsPage(title = stringResource(R.string.map_title), onBack = onBack) {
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
        StreetsKeep(shown, loaded, page.removing, streets, actions)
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

@Composable
private fun StreetsKeep(
    prefs: PhonePrefsState,
    loaded: Boolean,
    removing: Boolean,
    streets: StreetsKeepModel,
    actions: MapPageActions,
) {
    val keep = streetsKeepLines(streets, prefs.streetsOnMap)
    if (!keep.offered) return
    KeepShownEffect(actions.onStreetsKeepShown)
    SegmentedChoice(
        label = stringResource(R.string.map_keep),
        options = streets.radii.map { Choice(it.radius, it.label) },
        chosen = prefs.streetsKeepRadius,
        onChoose = actions.onStreetsKeepRadius,
        modifier = Modifier.padding(top = 8.dp),
        enabled = loaded,
    )
    streetsEstimate(streets, prefs.streetsKeepRadius)?.let {
        Text(text = it, color = WartuiTheme.colors.hint, style = WartuiTheme.type.body)
    }
    keep.next?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    Summary(R.string.map_streets_keep_summary)
    if (keep.offersRefresh) {
        BlockButton(
            text = stringResource(R.string.map_keep_refresh),
            onClick = actions.onRefreshStreets,
            enabled = loaded && !removing,
        )
    }
    if (keep.offersCancel) {
        BlockButton(text = stringResource(R.string.map_territories_cancel), onClick = actions.onCancelStreets)
    }
    keep.lines.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
    keep.total?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    keep.areas.forEach { area ->
        key(area.id) { AreaRow(area, enabled = keep.offersRemove && !removing, onRemove = { actions.onRemoveArea(area) }) }
    }
}

/** One kept area: the core's line, which wraps, beside its REMOVE, dim and deaf while [enabled] is false. */
@Composable
private fun AreaRow(
    area: StreetsArea,
    enabled: Boolean,
    onRemove: () -> Unit,
) {
    val colors = WartuiTheme.colors
    val ink = if (enabled) colors.text else colors.dim
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        StatusLine(area.line, modifier = Modifier.weight(1f), maxLines = Int.MAX_VALUE)
        val description = stringResource(R.string.map_streets_remove_description, area.line.text)
        Box(
            modifier =
                Modifier
                    .heightIn(min = 48.dp)
                    .border(WartuiTheme.rule, ink, WartuiTheme.shape)
                    .clickable(enabled = enabled, onClick = onRemove)
                    .clearAndSetSemantics {
                        contentDescription = description
                        role = Role.Button
                        if (!enabled) disabled()
                    }.padding(horizontal = 12.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(text = stringResource(R.string.map_streets_remove), color = ink, style = WartuiTheme.type.body)
        }
    }
}

/**
 * Tells [onShown] while a save for offline, the streets' or the territories', is on screen: as it
 * enters composition on a started screen, and again as the app returns; false as it leaves, by
 * its switch going off, the key being cleared or the page closing, and as the app goes to the
 * background. Tying it to the part's composition rather than the page's route ends it however the
 * part leaves.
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
        onStreetsKeepRadius = {},
        onRefreshStreets = {},
        onCancelStreets = {},
        onStreetsKeepShown = {},
        onRemoveArea = {},
        onConfirmRemove = {},
        onCancelRemove = {},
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
    tileMaxZoom = 14u,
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

/** A preview's streets keep. The lines are sample text, not the core's wording, and name no place. */
internal fun sampleStreets(
    radii: List<StreetsChoice> = SampleStreetsRadii,
    progress: KeepProgress? = null,
    told: TextLine? = null,
    total: TextLine? = null,
    areas: List<StreetsArea> = emptyList(),
    next: TextLine? = null,
) = StreetsKeepModel(radii = radii, progress = progress, told = told, total = total, areas = areas, next = next, order = null)

private val SampleStreetsRadii =
    listOf(
        StreetsChoice(KeepRadius.SMALL, "50 mi", "to zoom 11, 2,310 tiles, up to 50 MB"),
        StreetsChoice(KeepRadius.MEDIUM, "100 mi", "to zoom 10, 2,288 tiles, up to 50 MB"),
        StreetsChoice(KeepRadius.LARGE, "250 mi", "to zoom 9, 2,890 tiles, up to 50 MB"),
    )

private val StreetsIdle = sampleStreets()

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPagePreview() {
    PreviewFrame {
        MapPage(
            prefs = PhonePrefsState(),
            page = MapPageState(saved = 13_002_342),
            territory = TerritoryOff,
            streets = StreetsIdle,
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
            streets = StreetsIdle,
            actions = NoMapActions,
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageUnreadPreview() {
    PreviewFrame {
        MapPage(
            prefs = null,
            page = MapPageState(),
            territory = TerritoryOff,
            streets = StreetsIdle,
            actions = NoMapActions,
            onBack = {},
        )
    }
}

@Composable
private fun TerritoryPreview(
    territory: TerritoryModel,
    prefs: PhonePrefsState = PhonePrefsState(territoriesShown = true),
) {
    PreviewFrame {
        MapPage(
            prefs = prefs,
            page = MapPageState(saved = 13_002_342),
            territory = territory,
            streets = StreetsIdle,
            actions = NoMapActions,
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 1700)
@Composable
private fun MapPageNoKeyPreview() {
    TerritoryPreview(sampleTerritory(TerritoryState.NEEDS_KEY, line = TextLine("a WDGWars key is needed", Tone.WARNING)))
}

@Preview(widthDp = 411, heightDp = 1700)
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

@Preview(widthDp = 411, heightDp = 1700)
@Composable
private fun MapPageReadyPreview() {
    TerritoryPreview(
        sampleTerritory(TerritoryState.READY, age = TextLine("5 h old", Tone.WARNING)),
        prefs = PhonePrefsState(territoriesShown = true, territoryRefresh = RefreshAge.HALF_HOUR),
    )
}

@Preview(widthDp = 411, heightDp = 1700)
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

/** The overlay on and ready, with save for offline's [keepProgress] and [keepTold]. */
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

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepIdlePreview() {
    KeepPreview()
}

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepStartingPreview() {
    KeepPreview(keepProgress = KeepProgress(on = 0u, of = 0u, line = "starting"))
}

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepLocatingPreview() {
    KeepPreview(
        keepProgress = KeepProgress(on = 0u, of = 0u, line = "waiting for a position: the phone's location is off"),
    )
}

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepRunningPreview() {
    KeepPreview(keepProgress = KeepProgress(on = 2u, of = 5u, line = "2 of 5"))
}

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepRefreshedPreview() {
    KeepPreview(keepTold = TextLine("refreshed 3,120 cells within 100 mi", Tone.OK))
}

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepCanceledPreview() {
    KeepPreview(keepTold = TextLine("refreshing the territories for offline use was canceled", Tone.HINT))
}

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepFailedPreview() {
    KeepPreview(keepTold = TextLine("the WDGWars territory data could not be saved", Tone.FAULT))
}

@Preview(widthDp = 411, heightDp = 2000)
@Composable
private fun MapPageKeepNoPositionPreview() {
    KeepPreview(
        keepTold =
            TextLine(
                "no position found within 2 minutes, so no territories were downloaded; try again under open sky",
                Tone.WARNING,
            ),
    )
}

/** The streets on, with the streets keep as [streets]. */
@Composable
private fun StreetsPreview(
    streets: StreetsKeepModel,
    page: MapPageState = MapPageState(saved = 13_002_342),
) {
    PreviewFrame {
        MapPage(
            prefs = PhonePrefsState(streetsKeepRadius = KeepRadius.MEDIUM),
            page = page,
            territory = TerritoryOff,
            streets = streets,
            actions = NoMapActions,
            onBack = {},
        )
    }
}

private val SampleAreas =
    listOf(
        "saved 3 hours ago, 100 mi, 2,288 tiles to zoom 10, 31.2 MB, here",
        "saved 3 days ago, 50 mi, 2,475 tiles to zoom 13, 31.2 MB, 120 mi away",
        "saved 9 days ago, 250 mi, 1,904 of 2,890 tiles to zoom 9, 49.9 MB, 310 mi away",
        "saved 12 days ago, 50 mi, 2,310 tiles to zoom 11, 38.6 MB, 85 mi away",
        "saved 41 days ago, 100 mi, 2,288 tiles to zoom 10, 27.5 MB, 640 mi away",
    ).mapIndexed { index, line -> StreetsArea(id = (index + 1).toULong(), line = TextLine(line, Tone.HINT)) }

/** The first [count] of the sample areas, newest first, with their total. */
private fun sampleKept(
    count: Int,
    total: String,
    next: String? = "saving here replaces the area saved 3 hours ago",
    progress: KeepProgress? = null,
    told: TextLine? = null,
) = sampleStreets(
    progress = progress,
    told = told,
    total = TextLine(total, Tone.HINT),
    areas = SampleAreas.take(count),
    next = next?.let { TextLine(it, Tone.HINT) },
)

private val ThreeKept = "3 of 5 offline areas saved, 112.3 MB"

private val OneKept = "1 of 5 offline areas saved, 31.2 MB"

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsIdlePreview() {
    StreetsPreview(sampleStreets(next = TextLine("saving here adds an area", Tone.HINT)))
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsNoPositionPreview() {
    val later = "the size shows once the phone has a position"
    StreetsPreview(
        sampleStreets(
            radii =
                listOf(
                    StreetsChoice(KeepRadius.SMALL, "50 mi", later),
                    StreetsChoice(KeepRadius.MEDIUM, "100 mi", later),
                    StreetsChoice(KeepRadius.LARGE, "250 mi", later),
                ),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsLocatingPreview() {
    StreetsPreview(
        sampleStreets(progress = KeepProgress(on = 0u, of = 0u, line = "waiting for a position: the phone's location is off")),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsStartingPreview() {
    StreetsPreview(sampleStreets(progress = KeepProgress(on = 0u, of = 0u, line = "starting")))
}

// A keep runs beside three areas, whose REMOVE takes no tap.
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun MapPageStreetsRunningPreview() {
    StreetsPreview(
        sampleKept(3, ThreeKept, progress = KeepProgress(on = 1_200u, of = 2_288u, line = "1,200 of 2,288 tiles, 18.3 MB")),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsKeptPreview() {
    StreetsPreview(
        sampleKept(1, OneKept, told = TextLine("saved 2,288 street tiles to zoom 10 within 100 mi", Tone.OK)),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsCappedPreview() {
    StreetsPreview(
        sampleStreets(
            told =
                TextLine(
                    "stopped at 50 MB with 1,904 of 2,288 street tiles saved; part of the area may show less detail",
                    Tone.HINT,
                ),
            total = TextLine("1 of 5 offline areas saved, 49.9 MB", Tone.HINT),
            areas =
                listOf(
                    StreetsArea(
                        id = 4u,
                        line = TextLine("saved under an hour ago, 100 mi, 1,904 of 2,288 tiles to zoom 10, 49.9 MB, here", Tone.HINT),
                    ),
                ),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsCanceledPreview() {
    StreetsPreview(sampleStreets(told = TextLine("keeping the streets for offline use was canceled", Tone.HINT)))
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsUnfetchedPreview() {
    StreetsPreview(
        sampleStreets(told = TextLine("the streets could not be fetched; check the phone's connection and try again", Tone.WARNING)),
    )
}

@Preview(widthDp = 411, heightDp = 1200)
@Composable
private fun MapPageStreetsUnsavedPreview() {
    StreetsPreview(
        sampleStreets(told = TextLine("the streets could not be saved on the phone; free some space and try again", Tone.FAULT)),
    )
}

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun MapPageStreetsThreeAreasPreview() {
    StreetsPreview(sampleKept(3, ThreeKept))
}

@Preview(widthDp = 411, heightDp = 1700)
@Composable
private fun MapPageStreetsFiveAreasPreview() {
    StreetsPreview(
        sampleKept(
            5,
            "5 of 5 offline areas saved, 178.4 MB",
            next = "5 areas saved; saving here replaces the oldest, saved 41 days ago",
        ),
    )
}

// REMOVE's confirmation, up over the page.
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun MapPageStreetsRemoveConfirmPreview() {
    StreetsPreview(sampleKept(3, ThreeKept), page = MapPageState(saved = 13_002_342, removeConfirm = SampleAreas[1]))
}

// A removal runs: REFRESH and every REMOVE take no tap until it ends.
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun MapPageStreetsRemovingPreview() {
    StreetsPreview(sampleKept(3, ThreeKept), page = MapPageState(saved = 13_002_342, removing = true))
}
