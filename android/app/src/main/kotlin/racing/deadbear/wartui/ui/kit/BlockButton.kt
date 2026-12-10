package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A full-width, tall button in a square rule, sized for a thumb in a moving car. A [destructive]
 * one, which formats or wipes, is drawn in the fault color.
 *
 * A [locked] one is drawn as a disabled one is but still takes a tap, so the screen can say why
 * it is locked rather than hide the action. A screen reader hears it as locked.
 */
@Composable
fun BlockButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    destructive: Boolean = false,
    enabled: Boolean = true,
    locked: Boolean = false,
) {
    val colors = WartuiTheme.colors
    val color =
        when {
            !enabled || locked -> colors.dim
            destructive -> colors.fault
            else -> colors.text
        }
    val lockedState = stringResource(R.string.button_locked)
    Box(
        modifier =
            modifier
                .fillMaxWidth()
                .heightIn(min = 64.dp)
                .border(WartuiTheme.rule, color, WartuiTheme.shape)
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
                .semantics { if (locked) stateDescription = lockedState }
                .padding(horizontal = 16.dp, vertical = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            color = color,
            style = WartuiTheme.type.title,
            textAlign = TextAlign.Center,
        )
    }
}

@Preview(widthDp = 360)
@Composable
private fun BlockButtonPreview() {
    PreviewFrame {
        BlockButton(text = "Start capture", onClick = {})
        BlockButton(text = "Format SD card", onClick = {}, destructive = true)
        BlockButton(text = "Upload", onClick = {}, enabled = false)
        BlockButton(text = "Delete", onClick = {}, destructive = true, locked = true)
    }
}
