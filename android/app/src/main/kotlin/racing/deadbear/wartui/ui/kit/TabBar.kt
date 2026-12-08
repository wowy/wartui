package racing.deadbear.wartui.ui.kit

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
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
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The five tabs along the bottom: Device, Scan, Map, Captures, Settings. The [selected] one is
 * drawn inverse, as a terminal marks the line under its cursor.
 */
@Composable
fun TabBar(
    selected: Tab,
    onSelect: (Tab) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Column(modifier = modifier.fillMaxWidth().background(colors.raised)) {
        Box(modifier = Modifier.fillMaxWidth().height(WartuiTheme.rule).background(colors.dim))
        Row(modifier = Modifier.fillMaxWidth().selectableGroup()) {
            Tab.entries.forEach { tab ->
                val chosen = tab == selected
                Box(
                    modifier =
                        Modifier
                            .weight(1f)
                            .heightIn(min = 56.dp)
                            .background(if (chosen) colors.text else colors.raised)
                            .selectable(selected = chosen, role = Role.Tab, onClick = { onSelect(tab) }),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = stringResource(tab.label()),
                        color = if (chosen) colors.onFill else colors.text,
                        style = WartuiTheme.type.small,
                        textAlign = TextAlign.Center,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}

@StringRes
private fun Tab.label(): Int =
    when (this) {
        Tab.Device -> R.string.tab_device
        Tab.Scan -> R.string.tab_scan
        Tab.Map -> R.string.tab_map
        Tab.Captures -> R.string.tab_captures
        Tab.Settings -> R.string.tab_settings
    }

@Preview(widthDp = 360)
@Composable
private fun TabBarPreview() {
    PreviewFrame {
        TabBar(selected = Tab.Scan, onSelect = {})
    }
}
