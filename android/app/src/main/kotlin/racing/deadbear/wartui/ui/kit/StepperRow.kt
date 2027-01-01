package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A setting stepped through its values: [label], then `<` [value] `>`. A row the device or a
 * running capture holds fixed is drawn dim, with [lockReason] beneath it, and takes no taps.
 *
 * An arrow whose side has no further value, [canDecrease] or [canIncrease] false, is drawn dim and
 * takes no tap, so the operator sees the end of the range rather than a tap that does nothing. A
 * [note] says what the value shown means, beneath the row.
 */
@Composable
fun StepperRow(
    label: String,
    value: String,
    onDecrease: () -> Unit,
    onIncrease: () -> Unit,
    modifier: Modifier = Modifier,
    lockReason: String? = null,
    canDecrease: Boolean = true,
    canIncrease: Boolean = true,
    note: String? = null,
) {
    val colors = WartuiTheme.colors
    val unlocked = lockReason == null
    val ink = if (unlocked) colors.text else colors.dim
    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text = label, modifier = Modifier.weight(1f), color = ink, style = WartuiTheme.type.body)
            Arrow(
                text = stringResource(R.string.stepper_down),
                description = stringResource(R.string.stepper_down_description, label),
                ink = if (canDecrease) ink else colors.dim,
                enabled = unlocked && canDecrease,
                onClick = onDecrease,
            )
            Text(
                text = value,
                modifier = Modifier.widthIn(min = 64.dp),
                color = ink,
                style = WartuiTheme.type.body,
                textAlign = TextAlign.Center,
                maxLines = 1,
            )
            Arrow(
                text = stringResource(R.string.stepper_up),
                description = stringResource(R.string.stepper_up_description, label),
                ink = if (canIncrease) ink else colors.dim,
                enabled = unlocked && canIncrease,
                onClick = onIncrease,
            )
        }
        if (lockReason != null) {
            Text(text = lockReason, color = colors.dim, style = WartuiTheme.type.small)
        }
        if (note != null) {
            Text(text = note, color = colors.hint, style = WartuiTheme.type.small)
        }
    }
}

@Composable
private fun Arrow(
    text: String,
    description: String,
    ink: Color,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    Box(
        modifier =
            Modifier
                .size(48.dp)
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
                .clearAndSetSemantics {
                    contentDescription = description
                    if (!enabled) disabled()
                },
        contentAlignment = Alignment.Center,
    ) {
        Text(text = text, color = ink, style = WartuiTheme.type.title)
    }
}

@Preview(widthDp = 411)
@Composable
private fun StepperRowPreview() {
    PreviewFrame {
        StepperRow(label = "dwell", value = "250 ms", onDecrease = {}, onIncrease = {})
        StepperRow(
            label = "channels",
            value = "1-13",
            onDecrease = {},
            onIncrease = {},
            lockReason = "set while the capture runs",
        )
        StepperRow(label = "fan", value = "100%", onDecrease = {}, onIncrease = {}, canIncrease = false)
        StepperRow(
            label = "wardrive esp",
            value = "on",
            onDecrease = {},
            onIncrease = {},
            note = "any phone in range can connect",
        )
    }
}
