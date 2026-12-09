package racing.deadbear.wartui.ui.kit

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** One line of text, colored by its [tone], as a terminal's status line is. */
@Composable
fun StatusLine(
    text: String,
    tone: Tone,
    modifier: Modifier = Modifier,
) {
    Text(
        text = text,
        modifier = modifier,
        color = WartuiTheme.colors.tone(tone),
        style = WartuiTheme.type.body,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Preview(widthDp = 360)
@Composable
private fun StatusLinePreview() {
    PreviewFrame {
        StatusLine("scan wifi +bt", Tone.Text)
        StatusLine("pos none", Tone.Hint)
        StatusLine("gps ok 9 sats", Tone.Ok)
        StatusLine("N7 rebooted x1", Tone.Notice)
        StatusLine("waiting for a second node", Tone.Warning)
        StatusLine("all nodes silent", Tone.Fault)
    }
}
