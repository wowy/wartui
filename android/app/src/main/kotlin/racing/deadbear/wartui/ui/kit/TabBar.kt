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
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The five tabs along the bottom: Device, Scan, Map, Captures, Settings. The [selected] one is
 * drawn inverse, as a terminal marks the line under its cursor. A [marked] tab carries a `*`, as
 * an editor marks a file with changes not yet saved; a screen reader hears it said in words.
 */
@Composable
fun TabBar(
    selected: Tab,
    onSelect: (Tab) -> Unit,
    modifier: Modifier = Modifier,
    marked: Set<Tab> = emptySet(),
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
                    val label = stringResource(tab.label())
                    val said =
                        if (tab in marked) {
                            val description = stringResource(R.string.tab_marked_description, label)
                            Modifier.semantics { contentDescription = description }
                        } else {
                            Modifier
                        }
                    // A fifth of a 360 dp screen holds `Settings` and no more, so a longer label
                    // shrinks to fit rather than lose its mark.
                    val ink = if (chosen) colors.onFill else colors.text
                    val style = WartuiTheme.type.small
                    BasicText(
                        text = if (tab in marked) stringResource(R.string.tab_marked, label) else label,
                        modifier = said,
                        style = style.copy(textAlign = TextAlign.Center),
                        maxLines = 1,
                        color = { ink },
                        autoSize = TextAutoSize.StepBased(minFontSize = MIN_LABEL_SIZE, maxFontSize = style.fontSize),
                    )
                }
            }
        }
    }
}

/** The smallest a tab's label shrinks to. */
private val MIN_LABEL_SIZE = 9.sp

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
        TabBar(selected = Tab.Settings, onSelect = {}, marked = setOf(Tab.Settings))
    }
}
