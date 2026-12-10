package racing.deadbear.wartui.ui.kit

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The map's five heat steps, each a swatch over its label, dimmest first. A step [labels] does
 * not name reads as its word: zero, few, several, many, dense.
 *
 * The labels share one size: the theme's small one, or the largest below it at which every label
 * fits its column on one line. A range such as 10-29 misreads split at its hyphen, and five sizes
 * in one row would read as five kinds of label.
 */
@Composable
fun HeatLegend(
    modifier: Modifier = Modifier,
    labels: Map<Heat, String> = emptyMap(),
) {
    val colors = WartuiTheme.colors
    val small = WartuiTheme.type.small
    val texts = Heat.entries.map { labels[it] ?: stringResource(it.label()) }
    val measurer = rememberTextMeasurer()
    val gap = 4.dp
    val gapPx = with(LocalDensity.current) { gap.roundToPx() }
    BoxWithConstraints(modifier = modifier.fillMaxWidth()) {
        val column =
            if (constraints.hasBoundedWidth) (constraints.maxWidth - gapPx * (texts.size - 1)) / texts.size else Constraints.Infinity
        val style =
            remember(texts, column, small, measurer) {
                val sizes = fontSteps(small.fontSize.value, LEGEND_FLOOR)
                small.scaledTo(fittedSize(sizes, texts, column) { text, at -> measurer.wordWidth(text, small, at) })
            }
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(gap)) {
            Heat.entries.zip(texts).forEach { (heat, text) ->
                Column(modifier = Modifier.weight(1f)) {
                    Box(modifier = Modifier.fillMaxWidth().height(8.dp).background(colors.heat(heat), WartuiTheme.shape))
                    Text(text = text, color = colors.text, style = style, maxLines = 1, softWrap = false)
                }
            }
        }
    }
}

/** How small the labels may go. It only bounds the search: at any width a phone has, they fit above it. */
private const val LEGEND_FLOOR = 4f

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
        HeatLegend(labels = SampleLabels)
    }
}

/** At 320 dp and a large font, the five labels shrink together until the widest fits its column. */
@Preview(widthDp = 320, fontScale = 1.3f)
@Composable
private fun HeatLegendLargeFontPreview() {
    PreviewFrame {
        HeatLegend()
        HeatLegend(labels = SampleLabels)
    }
}

private val SampleLabels = mapOf(Heat.Zero to "0", Heat.Few to "1-9", Heat.Several to "10-29", Heat.Many to "30-79", Heat.Dense to "80+")
