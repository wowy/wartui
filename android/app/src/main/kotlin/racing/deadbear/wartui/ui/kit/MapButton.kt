package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A compact button that floats over the map: as wide as its label, on the raised color, so it
 * reads over streets and the grid alike, and still 48 dp tall for a thumb. A [BlockButton] would
 * take the map's whole width.
 */
@Composable
fun MapButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Box(
        modifier =
            modifier
                .heightIn(min = 48.dp)
                .widthIn(min = 48.dp)
                .background(colors.raised, WartuiTheme.shape)
                .border(WartuiTheme.rule, colors.text, WartuiTheme.shape)
                .clickable(role = Role.Button, onClick = onClick)
                .padding(horizontal = 12.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text = text, color = colors.text, style = WartuiTheme.type.body, maxLines = 1)
    }
}

@Preview(widthDp = 360)
@Composable
private fun MapButtonPreview() {
    PreviewFrame {
        MapButton(text = "LAYERS", onClick = {})
    }
}
