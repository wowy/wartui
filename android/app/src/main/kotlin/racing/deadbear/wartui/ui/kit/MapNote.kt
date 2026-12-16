package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A box of two lines over the map, on the raised color as the map's other lines are, so it reads
 * over streets and the grid alike. [title] wraps whole and is never cut: it is a name the operator
 * reads to tell one holder from another. The box takes no tap, so it never stands in for the map's
 * own gestures.
 */
@Composable
fun MapNote(
    title: String,
    line: String,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Column(
        modifier = modifier.background(colors.raised).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(text = title, color = colors.text, style = WartuiTheme.type.body, maxLines = Int.MAX_VALUE)
        Text(text = line, color = colors.text, style = WartuiTheme.type.body)
    }
}

/** A short name, then one of 47 characters, which wraps whole at a phone's width. */
@Preview(widthDp = 360)
@Composable
private fun MapNotePreview() {
    PreviewFrame {
        MapNote(title = "Synthetic Gang", line = "12 APs", modifier = Modifier.fillMaxWidth())
        MapNote(title = "The Very Long Synthetic Gang Name Used In Tests", line = "1 AP", modifier = Modifier.fillMaxWidth())
    }
}
