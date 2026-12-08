package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A node slot's tile, filled in its [tone] with its [label] (`N4`). Its color says how the node
 * stands, which a screen reader cannot see, so [state] says it in words (`stale`).
 */
@Composable
fun NodeTile(
    label: String,
    tone: Tone,
    state: String,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Tile(
        label = label,
        state = state,
        fill = colors.tone(tone),
        rule = colors.tone(tone),
        ink = colors.onFill,
        modifier = modifier,
    )
}

/** A slot with no node in it: an outline in the dim rule. */
@Composable
fun EmptyNodeTile(
    label: String,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Tile(
        label = label,
        state = stringResource(R.string.node_empty),
        fill = colors.ground,
        rule = colors.dim,
        ink = colors.dim,
        modifier = modifier,
    )
}

@Composable
private fun Tile(
    label: String,
    state: String,
    fill: Color,
    rule: Color,
    ink: Color,
    modifier: Modifier,
) {
    Box(
        modifier =
            modifier
                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                .aspectRatio(1f)
                .background(fill, WartuiTheme.shape)
                .border(WartuiTheme.rule, rule, WartuiTheme.shape)
                .semantics(mergeDescendants = true) { stateDescription = state },
        contentAlignment = Alignment.Center,
    ) {
        Text(text = label, color = ink, style = WartuiTheme.type.title, maxLines = 1)
    }
}

@Preview(widthDp = 360)
@Composable
private fun NodeTilePreview() {
    PreviewFrame {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            NodeTile(label = "N1", tone = Tone.Ok, state = "alive", modifier = Modifier.weight(1f))
            NodeTile(label = "N2", tone = Tone.Notice, state = "rebooted", modifier = Modifier.weight(1f))
            NodeTile(label = "N3", tone = Tone.Warning, state = "stale", modifier = Modifier.weight(1f))
            NodeTile(label = "N4", tone = Tone.Fault, state = "silent", modifier = Modifier.weight(1f))
            EmptyNodeTile(label = "N5", modifier = Modifier.weight(1f))
        }
    }
}
