package racing.deadbear.wartui.ui.kit

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** The map's five heat steps, each a swatch over its name, dimmest first. */
@Composable
fun HeatLegend(modifier: Modifier = Modifier) {
    val colors = WartuiTheme.colors
    Row(modifier = modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Heat.entries.forEach { heat ->
            Column(modifier = Modifier.weight(1f)) {
                Box(modifier = Modifier.fillMaxWidth().height(8.dp).background(colors.heat(heat), WartuiTheme.shape))
                Text(text = stringResource(heat.label()), color = colors.text, style = WartuiTheme.type.small, maxLines = 1)
            }
        }
    }
}

@StringRes
private fun Heat.label(): Int =
    when (this) {
        Heat.Zero -> R.string.heat_zero
        Heat.Few -> R.string.heat_few
        Heat.Several -> R.string.heat_several
        Heat.Many -> R.string.heat_many
        Heat.Dense -> R.string.heat_dense
    }

@Preview(widthDp = 360)
@Composable
private fun HeatLegendPreview() {
    PreviewFrame {
        HeatLegend()
    }
}
