package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme
import kotlin.math.roundToInt

/**
 * One bar of the channel chart: its [label] (`6`) and its [height], from 0 to 1. [startsBand] says
 * a band starts at it, which sets it apart from the bar before, and [guide] that its label is worth
 * drawing between the bands' where there is room.
 */
@Immutable
data class ChannelBar(
    val label: String,
    val height: Float,
    val startsBand: Boolean,
    val guide: Boolean,
)

/**
 * The per-channel chart: a bar for each channel, over one row of labels. The heights come scaled
 * from the app core; this only draws them.
 *
 * A bar is narrower than its channel's number, so only the channels [channelLabels] picks are
 * labeled. The labels are drawn rather than composed: a screen reader gets each channel from its
 * bar, labeled or not.
 */
@Composable
fun ChannelBars(
    bars: List<ChannelBar>,
    modifier: Modifier = Modifier,
) {
    val style = WartuiTheme.type.small.copy(color = WartuiTheme.colors.text)
    val measurer = rememberTextMeasurer()
    val labelHeight = remember(measurer, style) { measurer.measure("0", style).size.height }
    val underBar = with(LocalDensity.current) { labelHeight.toDp() }
    Layout(
        content = { bars.forEach { Bar(it, underBar) } },
        modifier =
            modifier
                .fillMaxWidth()
                .height(120.dp)
                .drawWithCache {
                    val width = size.width.roundToInt()
                    val spans = barSpans(bars, width, BAR_GAP.roundToPx(), BAND_GAP.roundToPx())
                    val labels =
                        channelLabels(bars, spans, width) { measurer.measure(it, style).size.width }
                            .map { measurer.measure(it.text, style) to Offset(it.x.toFloat(), size.height - labelHeight) }
                    onDrawBehind { labels.forEach { (text, at) -> drawText(text, topLeft = at) } }
                },
    ) { measurables, constraints ->
        val width = if (constraints.hasBoundedWidth) constraints.maxWidth else constraints.minWidth
        val height = constraints.minHeight
        val spans = barSpans(bars, width, BAR_GAP.roundToPx(), BAND_GAP.roundToPx())
        val placeables =
            measurables.zip(spans) { bar, span -> bar.measure(Constraints.fixed(span.right - span.left, height)) }
        layout(width, height) {
            // Left to right whatever the phone's language, as the labels under them are drawn.
            placeables.zip(spans).forEach { (bar, span) -> bar.place(span.left, 0) }
        }
    }
}

/** One channel's bar and its rule, [above] the chart's foot. A screen reader reads it as `6: 100%`. */
@Composable
private fun Bar(
    bar: ChannelBar,
    above: Dp,
) {
    val colors = WartuiTheme.colors
    val height = bar.height.coerceIn(0f, 1f)
    val description = stringResource(R.string.channel_bar_description, bar.label, (height * 100).roundToInt())
    Column(modifier = Modifier.clearAndSetSemantics { contentDescription = description }.padding(bottom = above)) {
        Box(modifier = Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.BottomCenter) {
            Box(modifier = Modifier.fillMaxWidth().fillMaxHeight(height).background(colors.text, WartuiTheme.shape))
        }
        Box(modifier = Modifier.fillMaxWidth().height(WartuiTheme.rule).background(colors.dim))
    }
}

/** The space between two bars. */
private val BAR_GAP = 2.dp

/** The space added before a band's first bar, so the bands read apart. */
private val BAND_GAP = 6.dp

@Preview(widthDp = 360)
@Composable
private fun ChannelBarsPreview() {
    PreviewFrame {
        ChannelBars(SampleBars)
    }
}

/** Wide enough for the guides' labels. */
@Preview(widthDp = 800)
@Composable
private fun ChannelBarsWidePreview() {
    PreviewFrame {
        ChannelBars(SampleBars)
    }
}

/** At twice the font size, the labels without room are left out, and no bar is. */
@Preview(widthDp = 360, fontScale = 2f)
@Composable
private fun ChannelBarsLargeFontPreview() {
    PreviewFrame {
        ChannelBars(SampleBars)
    }
}

@Preview(widthDp = 360)
@Composable
private fun ChannelBarsUsPreview() {
    PreviewFrame {
        ChannelBars(sampleBars((1..11) + (36..64 step 4) + (100..144 step 4) + (149..165 step 4)))
    }
}

/**
 * The busy channels, as a drive through a town hears them. The rest are near zero.
 * Declared above [SampleBars], which reads it as the file's properties initialize.
 */
private val SampleHeights =
    mapOf(1 to 0.9f, 6 to 1f, 11 to 0.7f, 36 to 0.4f, 40 to 0.2f, 44 to 0.3f, 48 to 0.15f, 100 to 0.2f, 149 to 0.5f, 157 to 0.35f)

/** Every channel a device can hold, its `all` list. */
internal val SampleBars = sampleBars((1..13) + (36..64 step 4) + (100..144 step 4) + (149..177 step 4))

private fun sampleBars(channels: List<Int>): List<ChannelBar> =
    channels.map { channel ->
        ChannelBar(
            label = channel.toString(),
            height = SampleHeights[channel] ?: (channel % 7 * 0.02f),
            startsBand = channel in setOf(1, 36, 100, 149),
            guide = channel in setOf(6, 11, 52, 116, 132, 165),
        )
    }
