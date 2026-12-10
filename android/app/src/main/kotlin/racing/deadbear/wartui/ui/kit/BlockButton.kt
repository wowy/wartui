package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.IntrinsicMeasurable
import androidx.compose.ui.layout.IntrinsicMeasureScope
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasurePolicy
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.constrainWidth
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A full-width, tall button in a square rule, sized for a thumb in a moving car. A [destructive]
 * one, which formats or wipes, is drawn in the fault color. Its label wraps between words and
 * shrinks rather than break one, so a large font on a narrow phone still reads it whole.
 *
 * A [locked] one is drawn as a disabled one is but still takes a tap, so the screen can say why
 * it is locked rather than hide the action. A screen reader hears it as locked.
 */
@Composable
fun BlockButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    destructive: Boolean = false,
    enabled: Boolean = true,
    locked: Boolean = false,
) {
    val colors = WartuiTheme.colors
    val color =
        when {
            !enabled || locked -> colors.dim
            destructive -> colors.fault
            else -> colors.text
        }
    val lockedState = stringResource(R.string.button_locked)
    Box(
        modifier =
            modifier
                .fillMaxWidth()
                .heightIn(min = 64.dp)
                .border(WartuiTheme.rule, color, WartuiTheme.shape)
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
                .semantics { if (locked) stateDescription = lockedState }
                .padding(horizontal = 16.dp, vertical = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        FittedLabel(text = text, color = color, style = WartuiTheme.type.title.copy(textAlign = TextAlign.Center))
    }
}

/**
 * [text] centered, wrapping between words. When its longest word is wider than a line, it shrinks
 * in half-sp steps, down to [LABEL_FLOOR], until that word fits, so a word never breaks inside.
 *
 * It measures and draws the text itself because a row of buttons asks for their intrinsic height,
 * as the map's two do to share one. `BoxWithConstraints` cannot answer that query, and
 * `BasicText`'s `autoSize` answers it at the unshrunk size, so a shrunk label would stand in a
 * button sized for a larger one.
 */
@Composable
private fun FittedLabel(
    text: String,
    color: Color,
    style: TextStyle,
) {
    val measurer = rememberTextMeasurer()
    var laidOut by remember { mutableStateOf<TextLayoutResult?>(null) }
    val policy =
        remember(text, style, measurer) {
            val words = wordsOf(text)
            val sizes = fontSteps(style.fontSize.value, LABEL_FLOOR)
            val layoutAt = { maxWidth: Int ->
                val size = fittedSize(sizes, words, maxWidth) { word, at -> measurer.wordWidth(word, style, at) }
                measurer.measure(text, style.scaledTo(size), constraints = Constraints(maxWidth = maxWidth))
            }
            object : MeasurePolicy {
                override fun MeasureScope.measure(
                    measurables: List<Measurable>,
                    constraints: Constraints,
                ): MeasureResult {
                    val result = layoutAt(constraints.maxWidth)
                    laidOut = result
                    return layout(constraints.constrainWidth(result.size.width), constraints.constrainHeight(result.size.height)) {}
                }

                override fun IntrinsicMeasureScope.minIntrinsicHeight(
                    measurables: List<IntrinsicMeasurable>,
                    width: Int,
                ): Int = layoutAt(width).size.height

                override fun IntrinsicMeasureScope.maxIntrinsicHeight(
                    measurables: List<IntrinsicMeasurable>,
                    width: Int,
                ): Int = layoutAt(width).size.height

                override fun IntrinsicMeasureScope.minIntrinsicWidth(
                    measurables: List<IntrinsicMeasurable>,
                    height: Int,
                ): Int = words.maxOfOrNull { measurer.wordWidth(it, style, sizes.first()) } ?: 0

                override fun IntrinsicMeasureScope.maxIntrinsicWidth(
                    measurables: List<IntrinsicMeasurable>,
                    height: Int,
                ): Int = measurer.measure(text, style, softWrap = false).size.width
            }
        }
    Layout(
        modifier =
            Modifier
                .semantics { this.text = AnnotatedString(text) }
                .drawBehind {
                    laidOut?.let {
                        drawText(it, color, topLeft = Offset((size.width - it.size.width) / 2f, (size.height - it.size.height) / 2f))
                    }
                },
        measurePolicy = policy,
    )
}

/** The smallest a button's label shrinks to: still read at a glance in a moving car. */
private const val LABEL_FLOOR = 12f

@Preview(widthDp = 360)
@Composable
private fun BlockButtonPreview() {
    PreviewFrame {
        BlockButton(text = "Start capture", onClick = {})
        BlockButton(text = "Format SD card", onClick = {}, destructive = true)
        BlockButton(text = "Upload", onClick = {}, enabled = false)
        BlockButton(text = "Delete", onClick = {}, destructive = true, locked = true)
    }
}

/** At 320 dp and a large font, a word wider than the button shrinks the label; a row keeps one height. */
@Preview(widthDp = 320, fontScale = 1.3f)
@Composable
private fun BlockButtonLargeFontPreview() {
    PreviewFrame {
        Row(modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            BlockButton(text = "LATEST CAPTURE", onClick = {}, modifier = Modifier.weight(1f).fillMaxHeight())
            BlockButton(text = "FOLLOW", onClick = {}, modifier = Modifier.weight(1f).fillMaxHeight())
        }
        BlockButton(text = "Format SD card", onClick = {}, destructive = true)
        BlockButton(text = "Upload", onClick = {}, enabled = false)
    }
}
