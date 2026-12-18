package racing.deadbear.wartui

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension

/**
 * The device settings page on ART, in the app's frame, over the shipped binding and the simulated
 * fleet: where leaving the page lands, which the shell decides. The app core lives as long as the
 * process, so the simulator may already be up when this test starts.
 */
@OptIn(ExperimentalTestApi::class)
class AppDeviceSettingsTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun `app returns to settings tab when device settings opened there are left with system back`() =
        compose.use {
            val row = hasText(context.getString(R.string.settings_device_settings)) and isEnabled()
            val page = context.getString(R.string.device_pairing_title)
            openSettingsWithDevice()

            onNode(row).performScrollTo().performClick()
            waitUntil(DEADLINE_MS) { exists(hasText(page)) }
            Espresso.pressBack()

            waitUntil(DEADLINE_MS) { exists(row) }
            onAllNodesWithText(page).assertCountEquals(0)
        }

    /** Opens the Settings tab with a device linked, simulating one when none is. */
    private fun ComposeContext.openSettingsWithDevice() {
        val settingsTab = context.getString(R.string.tab_settings)
        val row = hasText(context.getString(R.string.settings_device_settings)) and isEnabled()
        // The settings open off the main thread, and the tabs follow them.
        waitUntil(DEADLINE_MS) { exists(hasText(settingsTab)) }
        onNodeWithText(settingsTab).performClick()
        if (!exists(row)) {
            onNodeWithText(context.getString(R.string.tab_device)).performClick()
            val simulate = hasText(context.getString(R.string.device_simulate))
            waitUntil(DEADLINE_MS) { exists(simulate) }
            onNode(simulate).performClick()
            onNodeWithText(settingsTab).performClick()
        }
        waitUntil(DEADLINE_MS) { exists(row) }
    }
}
