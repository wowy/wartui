package racing.deadbear.wartui.ui.settings

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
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
        CacheChoice(shown.mapCache, loaded, actions.onCache)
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
        }
    }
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
        RefreshAge.NEVER,
    )

/** The next step down, or null at the shortest. */
internal fun RefreshAge.shorter(): RefreshAge? = RefreshSteps.getOrNull(RefreshSteps.indexOf(this) - 1)

/** The next step up, or null at never. */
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
        RefreshAge.NEVER -> R.string.map_refresh_never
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

/** The cache's cap, as one segmented choice: the chosen size is filled. */
@Composable
private fun CacheChoice(
    chosen: MapCache,
    enabled: Boolean,
    onChoose: (MapCache) -> Unit,
) {
    val colors = WartuiTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = stringResource(R.string.map_cache),
            color = if (enabled) colors.text else colors.dim,
            style = WartuiTheme.type.body,
        )
        Row(
            modifier = Modifier.fillMaxWidth().selectableGroup(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            MapCache.entries.forEach { size ->
                val selected = size == chosen
                val rule = if (enabled) colors.text else colors.dim
                Box(
                    modifier =
                        Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp)
                            .border(WartuiTheme.rule, rule, WartuiTheme.shape)
                            .background(if (selected) rule else colors.ground, WartuiTheme.shape)
                            .selectable(selected = selected, enabled = enabled, role = Role.RadioButton, onClick = { onChoose(size) }),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = stringResource(size.label()),
                        color = if (selected) colors.onFill else rule,
                        style = WartuiTheme.type.body,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }
    }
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
    )

/** A preview's territory model in [state]. The lines are sample text, not the core's wording. */
internal fun sampleTerritory(
    state: TerritoryState,
    line: TextLine? = null,
    told: TextLine? = null,
    age: TextLine? = null,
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
    keepRadii = emptyList(),
    keepProgress = null,
    keepTold = null,
    stored = null,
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
        prefs = PhonePrefsState(territoriesShown = true, territoryRefresh = RefreshAge.NEVER),
    )
}
