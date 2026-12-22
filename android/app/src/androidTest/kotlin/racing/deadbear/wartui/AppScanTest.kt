package racing.deadbear.wartui

import android.Manifest
import android.app.NotificationManager
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performScrollTo
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.service.CaptureService
import racing.deadbear.wartui.ui.scan.ScanTags

/**
 * The app on ART, over the shipped binding and the simulated fleet, driven by touch. The capture
 * it writes is test data, in the app's own storage. It is one flow: the app core lives as long as
 * the process, so a test after it finds its capture, and the simulator still up.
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
         * Start asks for location, then for notifications, and the system's dialog would stand
         * over the app. Granted before the activity starts, the gate reads them granted and nothing
         * asks. Location granted also lets the capture's service run.
         */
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
    fun `app scans on the simulator when start is tapped`() =
        compose.use {
            startSimulatedScan(context)
            // The capture's service keeps it alive with the screen off, and shows its notification.
            waitUntil(DEADLINE_MS) { captureNotified() }

            stopScan(context)
            // Started with Bluetooth, so its figures show whatever it heard.
            onNodeWithTag(ScanTags.COUNT_WIFI).performScrollTo().assertIsDisplayed()
            onNodeWithTag(ScanTags.COUNT_WIFI).assert(hasNoText("~0"))
            onNodeWithTag(ScanTags.COUNT_BLUETOOTH).performScrollTo().assertIsDisplayed()
            onNodeWithTag(ScanTags.SUMMARY_BANDS).performScrollTo().assertIsDisplayed()
            onNodeWithTag(ScanTags.SUMMARY_WIFI_SIGHTINGS).assert(hasNoText("0"))
            onNodeWithTag(ScanTags.SUMMARY_BLUETOOTH_SIGHTINGS).performScrollTo().assertIsDisplayed()
            onNodeWithTag(ScanTags.SUMMARY_FILE).performScrollTo().assertIsDisplayed()
            // The simulator's capture is test data, which no site takes: UPLOAD is locked, and says why.
            waitUntil(DEADLINE_MS) { exists(hasTestTag(ScanTags.UPLOAD_LOCK)) }
            onNodeWithTag(ScanTags.UPLOAD_LOCK)
                .performScrollTo()
                .assertIsDisplayed()
                .assertTextEquals(context.getString(R.string.captures_test_data))
            onNodeWithTag(ScanTags.UPLOAD).assertIsNotEnabled()
            // The operator stopped it, so the summary gives no reason.
            onNodeWithTag(ScanTags.SUMMARY_REASON).assertDoesNotExist()
            waitUntil(DEADLINE_MS) { !captureNotified() }
        }

    private fun captureNotified(): Boolean =
        context
            .getSystemService(NotificationManager::class.java)
            .activeNotifications
            .any { it.id == CaptureService.NOTIFICATION_ID }
}
