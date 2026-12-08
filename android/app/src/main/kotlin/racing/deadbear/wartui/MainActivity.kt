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
import racing.deadbear.wartui.ui.device.DeviceViewModel
import racing.deadbear.wartui.ui.scan.ScanViewModel
import racing.deadbear.wartui.ui.shell.Shell
import racing.deadbear.wartui.ui.shell.ShellViewModel
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** The app's one activity: the shell and its tabs, over the app core the process holds. */
class MainActivity : ComponentActivity() {
    private val core: AppCore
        get() = (application as WartuiApplication).core

    private val shell: ShellViewModel by viewModels { factory { ShellViewModel(core) } }
    private val scan: ScanViewModel by viewModels { factory { ScanViewModel(core) } }
    private val device: DeviceViewModel by viewModels { factory { DeviceViewModel(core) } }

    override fun onCreate(savedInstanceState: Bundle?) {
        // The app is dark whatever the system's mode, so its bars keep light icons.
        val bars = SystemBarStyle.dark(Color.TRANSPARENT)
        enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
        super.onCreate(savedInstanceState)
        setContent {
            WartuiTheme {
                Shell(shell = shell, scan = scan, device = device)
            }
        }
    }
}

private inline fun <reified T : ViewModel> factory(crossinline build: () -> T): ViewModelProvider.Factory =
    viewModelFactory { initializer { build() } }
