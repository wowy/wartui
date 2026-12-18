package racing.deadbear.wartui.ui.kit

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A bar that floats over the bottom of a page while the page holds something to settle, such as
 * rows staged for APPLY or DISCARD. Shown only then, it cannot sit unseen below the fold, and the
 * page needs no dimmed buttons while there is nothing to settle. It is drawn as the kit's sheets
 * are, raised under a top rule, so it reads as standing over the page rather than in it.
 *
 * It slides up while [visible] turns true and away once it turns false; composed visible, it is
 * up at once. It takes every touch that lands on it, so a tap on its edge reaches no row beneath.
 * The page under it pads its end by the bar's height, so its last item scrolls clear.
 */
@Composable
fun ActionBar(
    visible: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable RowScope.() -> Unit,
) {
    AnimatedVisibility(
        visible = visible,
        modifier = modifier,
        enter = slideInVertically { it },
        exit = slideOutVertically { it },
    ) {
        WartuiSheetContent(modifier = Modifier.pointerInput(Unit) {}) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                content = content,
            )
        }
    }
}

@Preview(widthDp = 360, heightDp = 240)
@Composable
private fun ActionBarPreview() {
    WartuiTheme {
        Box(modifier = Modifier.fillMaxSize().background(WartuiTheme.colors.ground)) {
            Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                StepperRow(label = "fan", value = "40%", onDecrease = {}, onIncrease = {})
                StepperRow(label = "gps rate", value = "5 Hz", onDecrease = {}, onIncrease = {})
                StepperRow(label = "sd speed", value = "fast", onDecrease = {}, onIncrease = {})
            }
            ActionBar(visible = true, modifier = Modifier.align(Alignment.BottomCenter)) {
                BlockButton(text = "APPLY", onClick = {}, modifier = Modifier.weight(1f))
                BlockButton(text = "DISCARD", onClick = {}, modifier = Modifier.weight(1f))
            }
        }
    }
}
