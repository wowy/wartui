package racing.deadbear.wartui.ui.kit

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.tooling.preview.Preview
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** The two names the marker sets. */
enum class Mark { Wartui, DeadBearRacing }

/** A name in Permanent Marker, the one place the app sets it. */
@Composable
fun Wordmark(
    mark: Mark,
    modifier: Modifier = Modifier,
) {
    val name =
        when (mark) {
            Mark.Wartui -> R.string.wordmark_wartui
            Mark.DeadBearRacing -> R.string.wordmark_dead_bear_racing
        }
    Text(
        text = stringResource(name),
        modifier = modifier.semantics { heading() },
        color = WartuiTheme.colors.text,
        style = WartuiTheme.type.wordmark,
    )
}

@Preview
@Composable
private fun WordmarkPreview() {
    PreviewFrame {
        Wordmark(Mark.Wartui)
        Wordmark(Mark.DeadBearRacing)
    }
}
