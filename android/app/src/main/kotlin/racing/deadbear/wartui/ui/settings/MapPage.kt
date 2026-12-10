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
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.SwitchRow
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** What the map page's taps call, each the ViewModel's action. */
data class MapPageActions(
    val onStreets: (Boolean) -> Unit,
    val onCache: (MapCache) -> Unit,
    val onClear: () -> Unit,
    val onErrors: (Boolean) -> Unit,
)

/**
 * The map page: streets on the map, how much of them the phone keeps, their size now with CLEAR,
 * and MapLibre's error lines. Every row is a phone preference and takes effect at once.
 *
 * CLEAR asks nothing first: with streets on, the cache fills again from OpenFreeMap as the map is
 * used. With streets off the cache is already empty, and CLEAR still runs and reads 0 MB. The
 * page draws no notice of its own when a clear ends: the size changes, and notices are the app
 * core's.
 */
@Composable
fun MapPage(
    prefs: PhonePrefsState?,
    page: MapPageState,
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
    }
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

private val NoMapActions = MapPageActions(onStreets = {}, onCache = {}, onClear = {}, onErrors = {})

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun MapPagePreview() {
    PreviewFrame {
        MapPage(
            prefs = PhonePrefsState(),
            page = MapPageState(saved = 13_002_342),
            actions = NoMapActions,
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun MapPageClearingPreview() {
    PreviewFrame {
        MapPage(
            prefs = PhonePrefsState(streetsOnMap = false, mapCache = MapCache.Mb200, mapErrorsLogged = true),
            page = MapPageState(saved = 0, clearing = true),
            actions = NoMapActions,
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun MapPageUnreadPreview() {
    PreviewFrame {
        MapPage(prefs = null, page = MapPageState(), actions = NoMapActions, onBack = {})
    }
}
