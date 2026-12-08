package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import racing.deadbear.wartui.ui.theme.WartuiTheme

private val Pad = 12.dp
private val TitleInset = 12.dp
private val TitleGap = 6.dp

/**
 * A box drawn in 1 dp rules with its [title] set into the top rule, as a terminal draws one:
 * `-- nodes: 12 ok, 1 stale --`.
 *
 * The rules are laid out as children rather than drawn, so the gap the title leaves comes from
 * its measured width without any state passing from layout to drawing.
 */
@Composable
fun TitledBox(
    title: String,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val ruleColor = WartuiTheme.colors.dim
    Layout(
        modifier = modifier,
        content = {
            Text(
                text = title,
                modifier = Modifier.semantics { heading() },
                color = WartuiTheme.colors.text,
                style = WartuiTheme.type.body,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Box { Column { content() } }
            // The top rule's two pieces, then the left, right and bottom rules.
            repeat(RULES) { Spacer(Modifier.background(ruleColor)) }
        },
    ) { measurables, constraints ->
        val rule = WartuiTheme.rule.roundToPx().coerceAtLeast(1)
        val pad = Pad.roundToPx()
        val inset = TitleInset.roundToPx()
        val gap = TitleGap.roundToPx()
        val side = rule + pad
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val body = measurables[1].measure(loose.offset(horizontal = -2 * side))
        val titleRoom = (constraints.maxWidth - 2 * (inset + gap)).coerceAtLeast(0)
        val head = measurables[0].measure(Constraints(maxWidth = titleRoom))
        val width =
            maxOf(body.width + 2 * side, head.width + 2 * (inset + gap))
                .coerceIn(constraints.minWidth, constraints.maxWidth)
        val ruleY = head.height / 2
        val bodyY = head.height + pad / 2
        val bottomY = (bodyY + body.height + pad).coerceAtLeast(ruleY + rule)
        val height = (bottomY + rule).coerceIn(constraints.minHeight, constraints.maxHeight)
        val gapEnd = inset + gap + head.width + gap
        val pieces =
            listOf(
                Piece(0, ruleY, inset, rule),
                Piece(gapEnd, ruleY, (width - gapEnd).coerceAtLeast(0), rule),
                Piece(0, ruleY, rule, bottomY + rule - ruleY),
                Piece(width - rule, ruleY, rule, bottomY + rule - ruleY),
                Piece(0, bottomY, width, rule),
            ).zip(measurables.drop(2)) { piece, measurable ->
                piece to measurable.measure(Constraints.fixed(piece.width, piece.height))
            }
        layout(width, height) {
            pieces.forEach { (piece, placeable) -> placeable.place(piece.x, piece.y) }
            head.place(inset + gap, 0)
            body.place(side, bodyY)
        }
    }
}

private const val RULES = 5

private data class Piece(
    val x: Int,
    val y: Int,
    val width: Int,
    val height: Int,
)

@Preview(widthDp = 360)
@Composable
private fun TitledBoxPreview() {
    PreviewFrame {
        TitledBox(title = "nodes: 12 ok, 1 stale") {
            StatusLine("N3 stale for 40 s", Tone.Warning)
            StatusLine("N7 rebooted x1", Tone.Notice)
        }
    }
}
