package racing.deadbear.wartui.ui.shell

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.Notice
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.Mark
import racing.deadbear.wartui.ui.kit.Wordmark
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.ui.toKit
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.sign
import racing.deadbear.wartui.core.Tone as CoreTone

/** How far a swipe sideways carries the banner before letting go dismisses it. */
private val SideDismiss = 96.dp

/** How far a swipe up carries the banner before letting go dismisses it. */
private val UpDismiss = 32.dp

/**
 * The core's [notice], drawn over the top of the screen as a heads-up card. It sits over the
 * layout rather than in it, so a notice coming or going never moves a tab.
 *
 * A swipe up, left or right past a threshold dismisses it, as does an accessibility action, since
 * not everyone can swipe. It takes no focus, and touches outside its card reach what lies below.
 *
 * It keeps drawing the last notice while it slides away, so its text does not blank on the way
 * out, and a newer notice replaces the text in place. A notice is new by its id, not its words:
 * the same words said again bring back a card the operator swiped away.
 */
@Composable
internal fun NoticeBanner(
    notice: Notice?,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val held = remember { mutableStateOf(notice) }
    SideEffect { if (notice != null) held.value = notice }
    val last = notice ?: held.value
    AnimatedVisibility(
        visible = notice != null,
        modifier = modifier,
        enter = slideInVertically { -it } + fadeIn(),
        exit = slideOutVertically { -it } + fadeOut(),
    ) {
        last?.let { NoticeCard(it, onDismiss) }
    }
}

@Composable
private fun NoticeCard(
    notice: Notice,
    onDismiss: () -> Unit,
) {
    val line = notice.line
    val colors = WartuiTheme.colors
    val scope = rememberCoroutineScope()
    val x = remember { Animatable(0f) }
    val y = remember { Animatable(0f) }
    var width by remember { mutableIntStateOf(0) }
    val side = with(LocalDensity.current) { SideDismiss.toPx() }
    val up = with(LocalDensity.current) { UpDismiss.toPx() }
    val dismiss = stringResource(R.string.notice_dismiss)
    // A new notice puts back a card swiped away, even one that comes while the last slides out,
    // or before the banner ever drew the dismissal.
    LaunchedEffect(notice.id) {
        x.snapTo(0f)
        y.snapTo(0f)
    }
    Box(
        modifier =
            Modifier
                .fillMaxWidth()
                .onSizeChanged { width = it.width }
                .offset { IntOffset(x.value.roundToInt(), y.value.roundToInt()) }
                .draggable(
                    state = rememberDraggableState { delta -> scope.launch { x.snapTo(x.value + delta) } },
                    orientation = Orientation.Horizontal,
                    onDragStopped = {
                        if (abs(x.value) > side) {
                            x.animateTo(sign(x.value) * width)
                            onDismiss()
                        } else {
                            x.animateTo(0f)
                        }
                    },
                ).draggable(
                    // Down has nowhere to go: the card is already at the top.
                    state = rememberDraggableState { delta -> scope.launch { y.snapTo((y.value + delta).coerceAtMost(0f)) } },
                    orientation = Orientation.Vertical,
                    onDragStopped = {
                        if (-y.value > up) onDismiss() else y.animateTo(0f)
                    },
                ).semantics(mergeDescendants = true) {
                    liveRegion = LiveRegionMode.Polite
                    customActions =
                        listOf(
                            CustomAccessibilityAction(dismiss) {
                                onDismiss()
                                true
                            },
                        )
                }.background(colors.raised, WartuiTheme.shape)
                .border(WartuiTheme.rule, colors.tone(line.tone.toKit()), WartuiTheme.shape)
                .padding(horizontal = 12.dp, vertical = 10.dp),
    ) {
        // A notice can carry a failure, which the operator needs to read whole.
        StatusLine(line, maxLines = Int.MAX_VALUE)
    }
}

// Previews: the banner over a tab, from invented notices. The text is sample data, not the app's
// wording.

@Composable
private fun BannerOverTab(line: TextLine) {
    WartuiTheme {
        Box(modifier = Modifier.fillMaxSize().background(WartuiTheme.colors.ground)) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Wordmark(Mark.Wartui)
                StatusLine(TextLine("device connected", CoreTone.OK))
                Placeholder(R.string.tab_scan)
            }
            NoticeBanner(
                notice = Notice(id = 1UL, line = line),
                onDismiss = {},
                modifier = Modifier.align(Alignment.TopCenter).padding(horizontal = 16.dp, vertical = 8.dp),
            )
        }
    }
}

@Preview(widthDp = 411, heightDp = 320)
@Composable
private fun NoticeOkPreview() {
    BannerOverTab(TextLine("fan 70% sent to the device", CoreTone.OK))
}

@Preview(widthDp = 411, heightDp = 320)
@Composable
private fun NoticeWarningPreview() {
    BannerOverTab(
        TextLine(
            "example key not saved: the phone refused to write the settings file, so the key " +
                "stays as it was until you set it again",
            CoreTone.WARNING,
        ),
    )
}
