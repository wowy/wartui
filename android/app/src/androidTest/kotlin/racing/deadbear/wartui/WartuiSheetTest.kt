package racing.deadbear.wartui

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.unit.dp
import androidx.test.espresso.Espresso
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createComposeExtension
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.ui.kit.WartuiSheet
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The kit's bottom sheet on ART, alone, shown and hidden by the test as a caller would. The upload
 * sheet stays up while it sends: undismissable, the sheet refuses a swipe, back and a tap outside
 * it, then takes each once the same composition turns dismissable, as when an upload ends. It also
 * opens whole, with no half-open stop.
 */
@OptIn(ExperimentalTestApi::class)
class WartuiSheetTest {
    @JvmField
    @RegisterExtension
    val compose = createComposeExtension()

    private var shown by mutableStateOf(true)
    private var dismissable by mutableStateOf(false)
    private var dismissals by mutableIntStateOf(0)

    @Test
    fun `sheet refuses swipe while undismissable and takes it after`() =
        compose.use {
            refusesThenTakes { body().performTouchInput { swipeDown() } }
        }

    @Test
    fun `sheet refuses back while undismissable and takes it after`() =
        compose.use {
            refusesThenTakes { Espresso.pressBackUnconditionally() }
        }

    @Test
    fun `sheet refuses scrim tap while undismissable and takes it after`() =
        compose.use {
            // A real touch above the sheet, in its own window. The scrim's "Close sheet" action
            // exists only while dismissable, so calling it would skip the guard under test.
            refusesThenTakes { window().performTouchInput { click(Offset(centerX, height * 0.1f)) } }
        }

    @Test
    fun `sheet opens whole when its body is taller than the screen`() =
        compose.use {
            show { Spacer(Modifier.testTag(BODY_TAG).height(TALL)) }

            // Half-open, its top would sit at half the window's height.
            val windowHeight = window().fetchSemanticsNode().boundsInRoot.height
            assertTrue(top() < windowHeight / 2, "top ${top()} of $windowHeight")
        }

    /** Opens an undismissable sheet, tries [wayOut] on it, then again once it is dismissable. */
    private fun ComposeContext.refusesThenTakes(wayOut: ComposeContext.() -> Unit) {
        show { Text(BODY, Modifier.testTag(BODY_TAG).fillMaxWidth().height(BODY_HEIGHT)) }
        val opened = top()

        wayOut()
        waitForIdle()
        body().assertIsDisplayed()
        assertEquals(opened, top(), SLACK_PX)
        assertEquals(0, dismissals)

        runOnIdle { dismissable = true }
        waitForIdle()
        wayOut()
        waitUntil(TIMEOUT_MS) { onAllNodesWithTag(TAG).fetchSemanticsNodes().isEmpty() }
        assertEquals(1, dismissals)
    }

    private fun ComposeContext.show(content: @Composable ColumnScope.() -> Unit) {
        setContent {
            WartuiTheme {
                if (shown) {
                    WartuiSheet(
                        onDismiss = {
                            dismissals++
                            shown = false
                        },
                        modifier = Modifier.testTag(TAG),
                        dismissable = dismissable,
                        content = content,
                    )
                }
            }
        }
        waitUntil(TIMEOUT_MS) { onAllNodesWithTag(TAG).fetchSemanticsNodes().isNotEmpty() }
        waitForIdle()
    }

    private fun ComposeContext.body(): SemanticsNodeInteraction = onNodeWithTag(BODY_TAG)

    /** The root of the sheet's own window, which the scrim fills. */
    private fun ComposeContext.window(): SemanticsNodeInteraction = onAllNodes(isRoot() and hasAnyDescendant(hasTestTag(TAG)))[0]

    /**
     * The body's top, in its window. The sheet's own modifier sits outside the offset that slides
     * it, so the sheet's node stays put while it moves: only what it holds shows where it is.
     */
    private fun ComposeContext.top(): Float = body().fetchSemanticsNode().positionInRoot.y

    private companion object {
        const val TAG = "sheet"
        const val BODY_TAG = "body"
        const val BODY = "Sending"
        const val TIMEOUT_MS = 5_000L
        const val SLACK_PX = 1.5f
        val BODY_HEIGHT = 160.dp
        val TALL = 4_000.dp
    }
}
