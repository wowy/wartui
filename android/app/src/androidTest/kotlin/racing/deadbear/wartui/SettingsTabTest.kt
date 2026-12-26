package racing.deadbear.wartui

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.createComposeExtension
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.ui.settings.NoSettingsActions
import racing.deadbear.wartui.ui.settings.SampleSettings
import racing.deadbear.wartui.ui.settings.SettingsScreen
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** The Settings tab's `phone cell` switch on ART, the tab composed alone from a sample state. */
@OptIn(ExperimentalTestApi::class)
class SettingsTabTest {
    @JvmField
    @RegisterExtension
    val compose = createComposeExtension()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun `settings tab shows phone cell when phone has a cellular radio`() =
        compose.use {
            setContent { WartuiTheme { SettingsScreen(state = SampleSettings.copy(cellRadio = true), actions = NoSettingsActions) } }

            onNodeWithText(context.getString(R.string.settings_phone_cell)).performScrollTo()
        }

    @Test
    fun `settings tab hides phone cell when phone has no cellular radio`() =
        compose.use {
            setContent { WartuiTheme { SettingsScreen(state = SampleSettings.copy(cellRadio = false), actions = NoSettingsActions) } }

            onNodeWithText(context.getString(R.string.settings_phone_bluetooth)).performScrollTo()
            onAllNodesWithText(context.getString(R.string.settings_phone_cell)).assertCountEquals(0)
        }
}
