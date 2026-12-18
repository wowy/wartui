package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.Image
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A square button that holds an icon, in the same rule as a [BlockButton], for an action that sits
 * beside a line rather than under it. It is 48 dp a side, a thumb's target. The icon is tinted at
 * draw time, so one white drawable follows the theme and dims when disabled. [label] is what a
 * screen reader says, since the icon has no words.
 */
@Composable
fun SquareButton(
    icon: Painter,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val colors = WartuiTheme.colors
    val color = if (enabled) colors.text else colors.dim
    Box(
        modifier =
            modifier
                .size(48.dp)
                .border(WartuiTheme.rule, color, WartuiTheme.shape)
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
                .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Image(painter = icon, contentDescription = null, modifier = Modifier.size(24.dp), colorFilter = ColorFilter.tint(color))
    }
}

@Preview(widthDp = 360)
@Composable
private fun SquareButtonPreview() {
    PreviewFrame {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            SquareButton(icon = painterResource(R.drawable.gear), label = "settings", onClick = {})
            SquareButton(icon = painterResource(R.drawable.gear), label = "settings", onClick = {}, enabled = false)
        }
    }
}
