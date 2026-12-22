package racing.deadbear.wartui

import android.content.Context
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import de.mannodermaus.junit5.compose.ComposeContext
import racing.deadbear.wartui.ui.scan.ScanTags

/** The longest any wait takes: the simulator's fleet comes up on its own clock. */
internal const val DEADLINE_MS = 60_000L

/**
 * Starts a scan on the simulated fleet, by touch, from wherever the app opens. The app core lives
 * as long as the process, so a test that runs after another finds the simulator already up, on
 * the Scan tab, with that test's summary maybe still shown.
 */
@OptIn(ExperimentalTestApi::class)
internal fun ComposeContext.startSimulatedScan(context: Context) {
    val simulate = hasText(context.getString(R.string.device_simulate))
    // The settings open off the main thread, and the tabs follow them.
    waitUntil(DEADLINE_MS) {
        exists(simulate) || exists(hasTestTag(ScanTags.START_WIFI_BT)) || exists(hasTestTag(ScanTags.DONE))
    }
    if (exists(simulate)) {
        onNode(simulate).performClick()
        onNodeWithText(context.getString(R.string.tab_scan)).performClick()
    }
    // On a small screen the summary is taller than the page, and a tap below the fold misses.
    if (exists(hasTestTag(ScanTags.DONE))) onNodeWithTag(ScanTags.DONE).performScrollTo().performClick()
    waitUntil(DEADLINE_MS) { exists(hasTestTag(ScanTags.START_WIFI_BT) and isEnabled()) }

    onNodeWithTag(ScanTags.START_WIFI_BT).performClick()
    // The scan may hold for a fix, which nothing on the emulator gives.
    waitUntil(DEADLINE_MS) {
        exists(hasTestTag(ScanTags.START_WITHOUT_FIX)) || exists(hasTestTag(ScanTags.COUNT_WIFI))
    }
    if (exists(hasTestTag(ScanTags.START_WITHOUT_FIX))) {
        onNodeWithTag(ScanTags.START_WITHOUT_FIX).performClick()
    }
    waitUntil(DEADLINE_MS) { exists(hasTestTag(ScanTags.COUNT_WIFI) and hasNoText("~0")) }
}

/** Stops the scan running, by touch, and returns its capture's file name from the summary. */
@OptIn(ExperimentalTestApi::class)
internal fun ComposeContext.stopScan(context: Context): String {
    // A running scan's page can outgrow a small screen too.
    onNodeWithTag(ScanTags.STOP).performScrollTo().performClick()
    onNodeWithText(context.getString(R.string.confirm_yes)).performClick()
    waitUntil(DEADLINE_MS) { exists(hasTestTag(ScanTags.SUMMARY_FILE)) }
    return onNodeWithTag(ScanTags.SUMMARY_FILE)
        .fetchSemanticsNode()
        .config
        .getOrNull(SemanticsProperties.Text)
        .orEmpty()
        .joinToString("") { it.text }
}

internal fun ComposeContext.exists(matcher: SemanticsMatcher): Boolean = onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()

/** A node whose text, merged from its children, is never [text]. */
internal fun hasNoText(text: String) =
    SemanticsMatcher("has no text $text") { node ->
        node.config
            .getOrNull(SemanticsProperties.Text)
            .orEmpty()
            .none { it.text == text }
    }
