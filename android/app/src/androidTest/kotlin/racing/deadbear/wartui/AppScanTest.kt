package racing.deadbear.wartui

import android.Manifest
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.ui.scan.ScanTags

/** The longest any wait takes: the simulator's fleet comes up on its own clock. */
private const val DEADLINE_MS = 60_000L

/**
 * The app on ART, over the shipped binding and the simulated fleet, driven by touch. The capture
 * it writes is test data, in the app's own storage.
 *
 * Compose's own test rule is JUnit 4, so the test drives Compose through the `android-junit`
 * plugin's extension, which Compose's test API marks experimental.
 */
@OptIn(ExperimentalTestApi::class)
class AppScanTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    companion object {
        /**
         * Simulate asks for location, and the system's dialog would stand over the app. Granted
         * before the activity starts, the gate reads it granted and nothing asks.
         */
        @JvmStatic
        @BeforeAll
        fun grantLocation() {
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val name = instrumentation.targetContext.packageName
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_FINE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_COARSE_LOCATION)
        }
    }

    @Test
    fun `app scans on the simulator when start is tapped`() =
        compose.use {
            // The settings open off the main thread, and the tabs follow them.
            waitUntil(DEADLINE_MS) { exists(hasText(context.getString(R.string.device_simulate))) }
            onNodeWithText(context.getString(R.string.device_simulate)).performClick()
            onNodeWithText(context.getString(R.string.tab_scan)).performClick()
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

            onNodeWithTag(ScanTags.STOP).performClick()
            onNodeWithText(context.getString(R.string.confirm_yes)).performClick()
            waitUntil(DEADLINE_MS) { exists(hasTestTag(ScanTags.SUMMARY_FILE)) }
            onNodeWithTag(ScanTags.SUMMARY_FILE).assertIsDisplayed()
        }
}

private fun ComposeContext.exists(matcher: SemanticsMatcher): Boolean = onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()

/** A node whose text, merged from its children, is never [text]. */
private fun hasNoText(text: String) =
    SemanticsMatcher("has no text $text") { node ->
        node.config
            .getOrNull(SemanticsProperties.Text)
            .orEmpty()
            .none { it.text == text }
    }
