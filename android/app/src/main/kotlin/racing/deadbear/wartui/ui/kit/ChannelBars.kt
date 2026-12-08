package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme
import kotlin.math.roundToInt

/** One bar of the channel chart: its [label] (`6`) and its [height], from 0 to 1. */
@Immutable
data class ChannelBar(
    val label: String,
    val height: Float,
)

/**
 * The per-channel chart: a bar for each channel, its label beneath. The heights come scaled from
 * the app core; this only draws them.
 */
@Composable
fun ChannelBars(
    bars: List<ChannelBar>,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Row(
        modifier = modifier.fillMaxWidth().height(120.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        bars.forEach { bar ->
            val percent = (bar.height.coerceIn(0f, 1f) * 100).roundToInt()
            val description = stringResource(R.string.channel_bar_description, bar.label, percent)
            Column(
                modifier =
                    Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .clearAndSetSemantics { contentDescription = description },
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.BottomCenter) {
                    Box(
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .fillMaxHeight(bar.height.coerceIn(0f, 1f))
                                .background(colors.text, WartuiTheme.shape),
                    )
                }
                Box(modifier = Modifier.fillMaxWidth().height(WartuiTheme.rule).background(colors.dim))
                Text(
                    text = bar.label,
                    color = colors.text,
                    style = WartuiTheme.type.small,
                    textAlign = TextAlign.Center,
                    maxLines = 1,
                )
            }
        }
    }
}

@Preview(widthDp = 360)
@Composable
private fun ChannelBarsPreview() {
    PreviewFrame {
        ChannelBars(SampleBars)
    }
}

internal val SampleBars =
    listOf(1 to 0.9f, 2 to 0.1f, 3 to 0.2f, 4 to 0.05f, 5 to 0.15f, 6 to 1f, 7 to 0.3f, 8 to 0.1f, 9 to 0.2f, 10 to 0.05f, 11 to 0.7f)
        .map { (channel, height) -> ChannelBar(channel.toString(), height) }
