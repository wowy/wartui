package racing.deadbear.wartui

import android.Manifest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.ui.captures.CapturesTags

/**
 * The Captures tab on ART, over a capture of the simulated fleet: listed, exported and deleted,
 * by touch. It stops before any upload: the capture is test data, which no site takes, and
 * nothing here asks for one.
 *
 * `AppScanTest` may have run first in the same process and left its capture, so this test follows
 * its own capture by name rather than waiting for an empty list.
 */
@OptIn(ExperimentalTestApi::class)
class AppCapturesTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    companion object {
        /** As `AppScanTest`'s: granted before the activity starts, nothing asks over the app. */
        @JvmStatic
        @BeforeAll
        fun grantLocation() {
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val name = instrumentation.targetContext.packageName
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_FINE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_COARSE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    @Test
    fun `captures tab lists a capture when a simulated scan has stopped`() =
        compose.use {
            startSimulatedScan(context)
            val capture = stopScan(context)

            onNodeWithText(context.getString(R.string.tab_captures)).performClick()
            val row = hasTestTag(CapturesTags.row(capture))
            waitUntil(DEADLINE_MS) { exists(row) }
            onNode(row).performScrollTo().performClick()

            onNodeWithTag(CapturesTags.EXPORT).performScrollTo().performClick()
            waitUntil(DEADLINE_MS) { exists(row and hasText("+ csv", substring = true)) }
            waitUntil(DEADLINE_MS) { exists(hasTestTag(CapturesTags.EXPORTED)) }
            onNodeWithTag(CapturesTags.EXPORTED).performScrollTo().assertIsDisplayed()

            // A test click reaches a node off the screen too, so each sheet is checked on it
            // before its button is tapped. CANCEL alone: DATABASE and WIGLE CSV leave the app.
            onNodeWithTag(CapturesTags.SHARE).performScrollTo().performClick()
            val shareSheet = hasTestTag(CapturesTags.SHARE_SHEET)
            waitUntil(DEADLINE_MS) { exists(shareSheet) }
            onNode(shareSheet).assertIsDisplayed()
            onNode(hasText(context.getString(R.string.captures_cancel)) and hasAnyAncestor(shareSheet)).performClick()
            waitUntil(DEADLINE_MS) { !exists(shareSheet) }

            onNodeWithTag(CapturesTags.DELETE).performScrollTo().performClick()
            val deleteSheet = hasTestTag(CapturesTags.DELETE_SHEET)
            val yes = hasText(context.getString(R.string.captures_delete)) and hasAnyAncestor(deleteSheet)
            waitUntil(DEADLINE_MS) { exists(yes) }
            onNode(deleteSheet).assertIsDisplayed()
            onNode(yes).performClick()
            waitUntil(DEADLINE_MS) { !exists(row) }
        }
}
