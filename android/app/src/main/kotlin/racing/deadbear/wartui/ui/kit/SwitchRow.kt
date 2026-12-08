package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A [label] and its toggle, drawn as `[on ]` or `[off]`. The whole row takes the tap, and a
 * screen reader hears a switch and its state rather than the brackets.
 */
@Composable
fun SwitchRow(
    label: String,
    on: Boolean,
    onToggle: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Row(
        modifier =
            modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .toggleable(value = on, role = Role.Switch, onValueChange = onToggle),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text = label, modifier = Modifier.weight(1f), color = colors.text, style = WartuiTheme.type.body)
        Text(
            text = stringResource(if (on) R.string.switch_on else R.string.switch_off),
            modifier = Modifier.clearAndSetSemantics {},
            color = if (on) colors.ok else colors.dim,
            style = WartuiTheme.type.body,
        )
    }
}

@Preview(widthDp = 360)
@Composable
private fun SwitchRowPreview() {
    PreviewFrame {
        SwitchRow(label = "remember this device", on = true, onToggle = {})
        SwitchRow(label = "upload when done", on = false, onToggle = {})
    }
}
