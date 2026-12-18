package racing.deadbear.wartui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.createComposeExtension
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.UpdateModel
import racing.deadbear.wartui.ui.device.DeviceScreen
import racing.deadbear.wartui.ui.device.DeviceSettingsPage
import racing.deadbear.wartui.ui.device.NoDeviceActions
import racing.deadbear.wartui.ui.device.NoPageActions
import racing.deadbear.wartui.ui.device.SampleConnected
import racing.deadbear.wartui.ui.device.SampleDeviceStep
import racing.deadbear.wartui.ui.device.SamplePage
import racing.deadbear.wartui.ui.device.UsbRow
import racing.deadbear.wartui.ui.settings.NoSettingsActions
import racing.deadbear.wartui.ui.settings.SampleSettings
import racing.deadbear.wartui.ui.settings.SettingsScreen
import racing.deadbear.wartui.ui.settings.label
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The device settings page and the Settings tab on ART, each composed alone from a sample state:
 * the device's rows and its pairing on the page, APPLY and DISCARD floating over it only while a
 * row is staged, BACK and the system back gesture leaving it, the device on USB and an update's
 * progress over it, and the Settings tab holding only the way there. The rows' values are sample
 * text.
 */
@OptIn(ExperimentalTestApi::class)
class DeviceSettingsPageTest {
    @JvmField
    @RegisterExtension
    val compose = createComposeExtension()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    /** Every device row the sample page gives. */
    private val deviceRows = SamplePage.rows.map { it.row }

    @Test
    fun `device settings page shows device rows and pairing`() =
        compose.use {
            setContent { WartuiTheme { DeviceSettingsPage(settings = SamplePage, actions = NoPageActions) } }

            deviceRows.forEach { row -> onNodeWithText(context.getString(row.label())).performScrollTo() }
            onNodeWithText(context.getString(R.string.device_pairing_title)).performScrollTo()
            onNodeWithText(context.getString(R.string.device_allow_pairing)).performScrollTo()
            onNodeWithText(context.getString(R.string.device_forget_pairings)).performScrollTo()
            onNodeWithText(context.getString(R.string.settings_format_sd)).performScrollTo()
        }

    @Test
    fun `device settings page shows no apply or discard when nothing is staged`() =
        compose.use {
            setContent { WartuiTheme { DeviceSettingsPage(settings = SamplePage.copy(dirty = false), actions = NoPageActions) } }

            onAllNodesWithText(context.getString(R.string.settings_apply)).assertCountEquals(0)
            onAllNodesWithText(context.getString(R.string.settings_discard)).assertCountEquals(0)
        }

    @Test
    fun `device settings page shows apply and discard in view when a row is staged`() =
        compose.use {
            setContent { WartuiTheme { DeviceSettingsPage(settings = SamplePage, actions = NoPageActions) } }

            // In view as the page opens, with no scroll: the bar floats over the page's bottom.
            onNodeWithText(context.getString(R.string.settings_apply)).assertIsDisplayed()
            onNodeWithText(context.getString(R.string.settings_discard)).assertIsDisplayed()
        }

    @Test
    fun `device settings page hides apply and discard when staged rows are settled`() =
        compose.use {
            var page by mutableStateOf(SamplePage)
            setContent { WartuiTheme { DeviceSettingsPage(settings = page, actions = NoPageActions) } }
            onNodeWithText(context.getString(R.string.settings_apply)).assertIsDisplayed()

            page = SamplePage.copy(dirty = false)

            onAllNodesWithText(context.getString(R.string.settings_apply)).assertCountEquals(0)
            onAllNodesWithText(context.getString(R.string.settings_discard)).assertCountEquals(0)
        }

    @Test
    fun `device settings page calls apply and discard when tapped`() =
        compose.use {
            var applied = 0
            var discarded = 0
            val actions = NoPageActions.copy(onApply = { applied++ }, onDiscard = { discarded++ })
            setContent { WartuiTheme { DeviceSettingsPage(settings = SamplePage, actions = actions) } }

            onNodeWithText(context.getString(R.string.settings_apply)).performClick()
            onNodeWithText(context.getString(R.string.settings_discard)).performClick()

            runOnIdle { assertEquals(1 to 1, applied to discarded) }
        }

    @Test
    fun `device settings page scrolls back clear of apply and discard when a row is staged`() =
        compose.use {
            var backs = 0
            setContent {
                WartuiTheme { DeviceSettingsPage(settings = SamplePage, actions = NoPageActions.copy(onBack = { backs++ })) }
            }

            // The page's end pads past the bar, so a swipe to the end leaves BACK above it.
            onNodeWithText(context.getString(R.string.settings_back)).performScrollTo()
            onRoot().performTouchInput { swipeUp(startY = centerY, endY = top) }
            onNodeWithText(context.getString(R.string.settings_back)).performClick()

            runOnIdle { assertEquals(1, backs) }
        }

    @Test
    fun `device settings page calls back when back is tapped`() =
        compose.use {
            var backs = 0
            setContent {
                WartuiTheme {
                    DeviceSettingsPage(settings = SamplePage.copy(dirty = false), actions = NoPageActions.copy(onBack = { backs++ }))
                }
            }

            onNodeWithText(context.getString(R.string.settings_back)).performScrollTo().performClick()

            runOnIdle { assertEquals(1, backs) }
        }

    @Test
    fun `device tab closes settings page when system back is pressed`() =
        compose.use {
            var backs = 0
            val open = SampleConnected.copy(settings = SamplePage)
            val actions = NoDeviceActions.copy(settings = NoPageActions.copy(onBack = { backs++ }))
            setContent { WartuiTheme { DeviceScreen(state = open, actions = actions) } }

            Espresso.pressBackUnconditionally()

            runOnIdle { assertEquals(1, backs) }
        }

    @Test
    fun `device tab shows connect on settings page when device is on usb`() =
        compose.use {
            var connects = 0
            val open = SampleConnected.copy(usb = UsbRow.Plugged(refused = false, locked = false), settings = SamplePage)
            setContent { WartuiTheme { DeviceScreen(state = open, actions = NoDeviceActions.copy(onConnectUsb = { connects++ })) } }

            onNodeWithText(context.getString(R.string.device_settings_title)).performScrollTo()
            onNodeWithText(context.getString(R.string.device_usb_connect)).performScrollTo().performClick()

            runOnIdle { assertEquals(1, connects) }
        }

    @Test
    fun `device tab shows stop on settings page when update runs`() =
        compose.use {
            var stops = 0
            val open =
                SampleConnected.copy(
                    update = UpdateModel(offer = null, running = SampleDeviceStep, outcome = null),
                    settings = SamplePage.copy(dirty = false),
                )
            setContent { WartuiTheme { DeviceScreen(state = open, actions = NoDeviceActions.copy(onStopUpdate = { stops++ })) } }

            onNodeWithText(context.getString(R.string.device_settings_title)).performScrollTo()
            onNodeWithText(context.getString(R.string.device_update_stop)).performScrollTo().performClick()

            runOnIdle { assertEquals(1, stops) }
        }

    @Test
    fun `device settings page sends a step when a row is nudged`() =
        compose.use {
            val nudged = mutableListOf<Pair<SettingsRow, Byte>>()
            val fanOnly = SamplePage.copy(rows = SamplePage.rows.filter { it.row == SettingsRow.FAN })
            setContent {
                WartuiTheme {
                    DeviceSettingsPage(settings = fanOnly, actions = NoPageActions.copy(onNudge = { row, delta -> nudged += row to delta }))
                }
            }

            val fan = context.getString(SettingsRow.FAN.label())
            onNodeWithContentDescription(context.getString(R.string.stepper_up_description, fan)).performClick()

            runOnIdle { assertEquals(listOf(SettingsRow.FAN to 1.toByte()), nudged) }
        }

    @Test
    fun `settings tab shows no device row and opens device settings when device is linked`() =
        compose.use {
            var opened = 0
            setContent {
                WartuiTheme {
                    SettingsScreen(state = SampleSettings, actions = NoSettingsActions.copy(onOpenDeviceSettings = { opened++ }))
                }
            }

            deviceRows.forEach { row -> onAllNodesWithText(context.getString(row.label())).assertCountEquals(0) }
            onAllNodesWithText(context.getString(R.string.settings_device_none)).assertCountEquals(0)
            onNodeWithText(context.getString(R.string.settings_device_settings)).performScrollTo().performClick()

            runOnIdle { assertEquals(1, opened) }
        }

    @Test
    fun `settings tab dims device settings and says why when no device is linked`() =
        compose.use {
            var opened = 0
            setContent {
                WartuiTheme {
                    SettingsScreen(
                        state = SampleSettings.copy(deviceTitle = null),
                        actions = NoSettingsActions.copy(onOpenDeviceSettings = { opened++ }),
                    )
                }
            }

            onNodeWithText(context.getString(R.string.settings_device_none)).performScrollTo()
            onNodeWithText(context.getString(R.string.settings_device_settings)).performScrollTo().performClick()

            runOnIdle { assertEquals(0, opened) }
        }
}
