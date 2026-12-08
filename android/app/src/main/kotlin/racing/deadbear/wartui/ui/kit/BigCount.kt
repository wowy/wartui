package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A glance value over its caption: `~1,204` over `unique APs`. The unique counts are what an
 * operator reads at a glance, so every screen that shows them shows them this big.
 *
 * The value comes worded: the app core decides how a count reads.
 */
@Composable
fun BigCount(
    value: String,
    caption: String,
    modifier: Modifier = Modifier,
    tone: Tone = Tone.Text,
) {
    // One node for a screen reader, which reads the value then its caption.
    Column(modifier = modifier.semantics(mergeDescendants = true) {}) {
        Text(
            text = value,
            color = WartuiTheme.colors.tone(tone),
            style = WartuiTheme.type.glance,
            maxLines = 1,
        )
        Text(
            text = caption,
            color = WartuiTheme.colors.text,
            style = WartuiTheme.type.small,
            maxLines = 1,
        )
    }
}

@Preview(widthDp = 360)
@Composable
private fun BigCountPreview() {
    PreviewFrame {
        Row {
            BigCount(value = "~1,204", caption = "unique APs", tone = Tone.Ok)
            Spacer(Modifier.width(24.dp))
            BigCount(value = "~312", caption = "unique BLE")
        }
    }
}
