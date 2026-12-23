package racing.deadbear.wartui

import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.LogcatBenchLog
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.core.SettingsException
import racing.deadbear.wartui.platform.net.TrafficRxBytes
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.store.SettingsGateState
import racing.deadbear.wartui.service.NotificationTap
import racing.deadbear.wartui.service.notificationTap
import racing.deadbear.wartui.ui.captures.CapturesViewModel
import racing.deadbear.wartui.ui.device.DeviceViewModel
import racing.deadbear.wartui.ui.kit.Tab
import racing.deadbear.wartui.ui.map.BenchCamera
import racing.deadbear.wartui.ui.map.BenchExtras
import racing.deadbear.wartui.ui.map.MapViewModel
import racing.deadbear.wartui.ui.map.TerritoryFetchWatch
import racing.deadbear.wartui.ui.map.benchCamera
import racing.deadbear.wartui.ui.scan.ScanViewModel
import racing.deadbear.wartui.ui.settings.SettingsRefusedScreen
import racing.deadbear.wartui.ui.settings.SettingsRefusedViewModel
import racing.deadbear.wartui.ui.settings.SettingsViewModel
import racing.deadbear.wartui.ui.shell.Shell
import racing.deadbear.wartui.ui.shell.ShellViewModel
import racing.deadbear.wartui.ui.shell.screenStaysOn
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The app's one activity: the shell and its tabs over the app core the process holds, or, when
 * the settings could not be opened and no core runs, the screen that says why. It lends the
 * permission gate, the system's screens and the file launcher its result launchers while it lives.
 *
 * The capture's notification opens it with an action, read into [taps] until the tabs act on it.
 * Android opens it too, as the device is plugged in and the operator accepts. It is single-top, so
 * either while it is up arrives in [onNewIntent] rather than a second copy.
 *
 * A bench build also reads a camera from adb's extras into [benchCameras], which shows the Map tab
 * and moves its camera there (`android/README.md` § "A bench build"). Any other build ignores them.
 */
class MainActivity : ComponentActivity() {
    private val app: WartuiApplication
        get() = application as WartuiApplication

    private val permissions: PermissionGate
        get() = app.permissions

    private val taps = MutableStateFlow<NotificationTap?>(null)

    private val benchCameras = MutableStateFlow<BenchCamera?>(null)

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
        app.androidFiles.attach(this)
        // A recreated activity's intent is the tap already acted on.
        if (savedInstanceState == null) read(intent)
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

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        read(intent)
    }

    /** The notification's tap [intent] carries. Recents relaunches with the first intent, already acted on. */
    private fun read(intent: Intent) {
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        notificationTap(intent.action)?.let { taps.value = it }
        benchCamera(BuildConfig.BENCH, intent.benchExtras())?.let { benchCameras.value = it }
    }

    override fun onResume() {
        super.onResume()
        // The operator may have changed a grant in system settings while away.
        permissions.refresh()
        // Accepting Android's offer to open the app for a device plugged in grants the device and
        // sends no answer. A resume follows it, whether it started this activity or reached
        // `onNewIntent`.
        app.usbHost.refresh()
    }

    override fun onDestroy() {
        app.androidPermissions.detach(this)
        app.androidScreens.detach(this)
        app.androidFiles.detach(this)
        super.onDestroy()
    }

    @Composable
    private fun Tabs(core: AppCore) {
        val shell = viewModel { ShellViewModel(core, app.prompter, app.notifications, app.bluetooth) }
        val scan =
            viewModel {
                ScanViewModel(
                    core,
                    permissions,
                    app.screens,
                    app.prompter,
                    app.bluetooth,
                    app.notifications,
                    app.phonePrefs,
                    app.captureBluetooth,
                    app.serviceStarter.refused,
                )
            }
        val device = viewModel { DeviceViewModel(core, permissions, app.bluetooth, app.prompter, app.notifications, app.usb, app.screens) }
        val map =
            viewModel {
                // A release ships a debug build, so only the bench flag keeps the bench's tools out of it.
                val benchLog = if (BuildConfig.BENCH) LogcatBenchLog() else NoBenchLog
                val fetchWatch = if (BuildConfig.BENCH) TerritoryFetchWatch(TrafficRxBytes(), benchLog) else null
                MapViewModel(core, app.phonePrefs, app.tileCache, Dispatchers.Default, benchLog = benchLog, fetchWatch = fetchWatch)
            }
        val settings =
            viewModel {
                SettingsViewModel(
                    core,
                    app.phonePrefs,
                    app.tileCache,
                    app.streetsKeeper,
                    app.prompter,
                    app.skippedMessages,
                    app.scanThrottle,
                    app.screens,
                )
            }
        val captures = viewModel { CapturesViewModel(core, app.androidFiles) }
        LaunchedEffect(core) { keepScreenOn(core) }
        val tap by taps.collectAsStateWithLifecycle()
        LaunchedEffect(tap) {
            when (tap) {
                NotificationTap.Scan -> {
                    shell.show(Tab.Scan)
                }

                NotificationTap.Stop -> {
                    shell.show(Tab.Scan)
                    scan.stop()
                }

                NotificationTap.Device -> {
                    shell.show(Tab.Device)
                }

                null -> {
                    return@LaunchedEffect
                }
            }
            taps.value = null
        }
        val benchCamera by benchCameras.collectAsStateWithLifecycle()
        LaunchedEffect(benchCamera) {
            val camera = benchCamera ?: return@LaunchedEffect
            shell.show(Tab.Map)
            map.benchCamera(camera)
            // Only the camera applied: one an intent brought meanwhile waits for the next run.
            benchCameras.compareAndSet(camera, null)
        }
        Shell(shell = shell, scan = scan, device = device, map = map, settings = settings, captures = captures)
    }

    /**
     * Keeps the screen on while a capture runs and the operator's switch is on, and lets it sleep
     * otherwise. The flag is the window's, so a recreated activity sets it again from here.
     *
     * The flag outlives the collection that set it, so a collection that stops clears it: the
     * shell leaving composition or the activity stopping leaves no screen held on. Starting again
     * sets it from the flow.
     */
    private suspend fun keepScreenOn(core: AppCore) {
        repeatOnLifecycle(Lifecycle.State.STARTED) {
            val keepAlive = core.models.map { it.wants.keepAlive }.distinctUntilChanged()
            try {
                combine(keepAlive, app.phonePrefs.state, ::screenStaysOn)
                    .distinctUntilChanged()
                    .collect { on ->
                        if (on) {
                            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                        } else {
                            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                        }
                    }
            } finally {
                // A cancelled collection may finish off the main thread, and a window's flags
                // change only on it.
                runOnUiThread { window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
            }
        }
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

/** The bench's camera extras, each null when absent. */
private fun Intent.benchExtras() =
    BenchExtras(
        lat = floatExtra("lat"),
        lon = floatExtra("lon"),
        zoom = floatExtra("zoom"),
        toZoom = floatExtra("to_zoom"),
        ms = if (hasExtra("ms")) getLongExtra("ms", 0L) else null,
        overlay = if (hasExtra("overlay")) getBooleanExtra("overlay", false) else null,
    )

private fun Intent.floatExtra(name: String): Float? = if (hasExtra(name)) getFloatExtra(name, Float.NaN) else null
