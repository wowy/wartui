package racing.deadbear.wartui

import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.SettingsException
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.store.SettingsGateState
import racing.deadbear.wartui.ui.device.DeviceViewModel
import racing.deadbear.wartui.ui.scan.ScanViewModel
import racing.deadbear.wartui.ui.settings.SettingsRefusedScreen
import racing.deadbear.wartui.ui.settings.SettingsRefusedViewModel
import racing.deadbear.wartui.ui.shell.Shell
import racing.deadbear.wartui.ui.shell.ShellViewModel
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The app's one activity: the shell and its tabs over the app core the process holds, or, when
 * the settings could not be opened and no core runs, the screen that says why. It lends the
 * permission gate and the system's screens its result launchers while it lives.
 */
class MainActivity : ComponentActivity() {
    private val app: WartuiApplication
        get() = application as WartuiApplication

    private val permissions: PermissionGate
        get() = app.permissions

    override fun onCreate(savedInstanceState: Bundle?) {
        // The app is dark whatever the system's mode, so its bars keep light icons.
        val bars = SystemBarStyle.dark(Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        super.onCreate(savedInstanceState)
        // Before the activity starts, as a result launcher must be registered.
        app.androidPermissions.attach(this)
        // The gate's first read, in Application.onCreate, had no activity to ask for rationale,
        // so a grant denied once reads as denied for good until it reads again.
        permissions.refresh()
        app.androidScreens.attach(this)
        setContent {
            WartuiTheme {
                val settings by app.settings.state.collectAsStateWithLifecycle()
                when (val state = settings) {
                    // The application opens the settings off the main thread, from its start.
                    SettingsGateState.Opening -> Unit

                    is SettingsGateState.Open -> Tabs(state.core)

                    is SettingsGateState.Refused -> Refused(state.error)
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        // The operator may have changed a grant in system settings while away.
        permissions.refresh()
    }

    override fun onDestroy() {
        app.androidPermissions.detach(this)
        app.androidScreens.detach(this)
        super.onDestroy()
    }

    @Composable
    private fun Tabs(core: AppCore) {
        val shell = viewModel { ShellViewModel(core, app.prompter) }
        val scan = viewModel { ScanViewModel(core, permissions, app.screens, app.prompter) }
        val device = viewModel { DeviceViewModel(core, permissions, app.prompter) }
        Shell(shell = shell, scan = scan, device = device)
    }

    @Composable
    private fun Refused(error: SettingsException) {
        val refused = viewModel { SettingsRefusedViewModel(app.settings) }
        val confirming by refused.confirming.collectAsStateWithLifecycle()
        SettingsRefusedScreen(
            error = error,
            confirmingReset = confirming,
            onReset = refused::reset,
            onConfirmReset = refused::confirmReset,
            onCancelReset = refused::cancelReset,
        )
    }
}
