package racing.deadbear.wartui

import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.ui.device.DeviceViewModel
import racing.deadbear.wartui.ui.scan.ScanViewModel
import racing.deadbear.wartui.ui.shell.Shell
import racing.deadbear.wartui.ui.shell.ShellViewModel
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The app's one activity: the shell and its tabs, over the app core the process holds. It lends
 * the permission gate and the system's screens its result launchers while it lives.
 */
class MainActivity : ComponentActivity() {
    private val app: WartuiApplication
        get() = application as WartuiApplication

    private val core: AppCore
        get() = app.core

    private val permissions: PermissionGate
        get() = app.permissions

    private val shell: ShellViewModel by viewModels { factory { ShellViewModel(core) } }
    private val scan: ScanViewModel by viewModels { factory { ScanViewModel(core) } }
    private val device: DeviceViewModel by viewModels { factory { DeviceViewModel(core, permissions) } }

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
                Shell(shell = shell, scan = scan, device = device)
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
}

private inline fun <reified T : ViewModel> factory(crossinline build: () -> T): ViewModelProvider.Factory =
    viewModelFactory { initializer { build() } }
