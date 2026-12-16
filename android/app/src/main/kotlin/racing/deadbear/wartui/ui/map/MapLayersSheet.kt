package racing.deadbear.wartui.ui.map

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.ui.NoTerritory
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.TerritoryLines
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.SwitchRow
import racing.deadbear.wartui.ui.kit.WartuiSheet
import racing.deadbear.wartui.ui.kit.WartuiSheetContent

/**
 * The Map tab's layers sheet: the WDGWars territories switch, and the core's line when something
 * is in the way. Refresh after, the data's age, a fetch's progress and CANCEL live on the
 * Settings tab's `map` page;
 * the sheet keeps to what is read at a glance over the map.
 *
 * With no WDGWars key, API KEYS closes the sheet and opens the Settings tab's API keys page.
 */
@Composable
fun MapLayersSheet(
    territoriesOn: Boolean?,
    territory: TerritoryLines,
    onTerritories: (Boolean) -> Unit,
    onOpenKeys: () -> Unit,
    onDismiss: () -> Unit,
) {
    WartuiSheet(onDismiss = onDismiss) {
        LayersBody(territoriesOn, territory, onTerritories, onOpenKeys)
    }
}

/** The sheet's body, apart from the sheet, which a preview cannot draw outside a window. */
@Composable
internal fun MapLayersContent(
    territoriesOn: Boolean?,
    territory: TerritoryLines,
    onTerritories: (Boolean) -> Unit,
    onOpenKeys: () -> Unit,
    modifier: Modifier = Modifier,
) {
    WartuiSheetContent(modifier = modifier) {
        LayersBody(territoriesOn, territory, onTerritories, onOpenKeys)
    }
}

@Composable
private fun ColumnScope.LayersBody(
    territoriesOn: Boolean?,
    territory: TerritoryLines,
    onTerritories: (Boolean) -> Unit,
    onOpenKeys: () -> Unit,
) {
    // Until the saved value is read, the switch shows off, dim, and takes no tap.
    SwitchRow(
        label = stringResource(R.string.map_territories),
        on = territoriesOn ?: false,
        onToggle = onTerritories,
        enabled = territoriesOn != null,
    )
    territory.sheetLines.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
    if (territory.offersKeys) {
        BlockButton(text = stringResource(R.string.map_territories_keys), onClick = onOpenKeys)
    }
}

// Previews: the lines are sample text, not the core's wording.

@Composable
private fun LayersPreview(
    territoriesOn: Boolean?,
    territory: TerritoryLines,
) {
    PreviewFrame {
        MapLayersContent(territoriesOn = territoriesOn, territory = territory, onTerritories = {}, onOpenKeys = {})
    }
}

@Preview(widthDp = 360)
@Composable
private fun MapLayersOffPreview() {
    LayersPreview(territoriesOn = false, territory = NoTerritory)
}

@Preview(widthDp = 360)
@Composable
private fun MapLayersNoKeyPreview() {
    LayersPreview(
        territoriesOn = true,
        territory = sheetSample(TextLine("a WDGWars key is needed", Tone.WARNING)).copy(offersKeys = true),
    )
}

@Preview(widthDp = 360)
@Composable
private fun MapLayersZoomedOutPreview() {
    LayersPreview(
        territoriesOn = true,
        territory = sheetSample(TextLine("zoom in to see WDGWars territories", Tone.HINT)),
    )
}

@Preview(widthDp = 360)
@Composable
private fun MapLayersToldPreview() {
    LayersPreview(
        territoriesOn = true,
        territory = sheetSample(TextLine("the WDGWars territory data could not be saved", Tone.FAULT)),
    )
}

/** A fetch runs: the sheet shows the switch on and no line. */
@Preview(widthDp = 360)
@Composable
private fun MapLayersFetchingPreview() {
    LayersPreview(
        territoriesOn = true,
        territory = sheetSample(TextLine("fetching WDGWars territories", Tone.HINT)).copy(sheetLines = emptyList(), offersCancel = true),
    )
}

private fun sheetSample(line: TextLine) = NoTerritory.copy(lines = listOf(line), sheetLines = listOf(line))
