package racing.deadbear.wartui

import android.app.Application
import android.system.Os
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.BindingAppCore
import racing.deadbear.wartui.appcore.BindingCoreHandle
import racing.deadbear.wartui.appcore.LogcatLog
import racing.deadbear.wartui.appcore.LogcatSink
import racing.deadbear.wartui.appcore.ModelRepository
import racing.deadbear.wartui.core.AppConfig
import racing.deadbear.wartui.core.HostBuild
import racing.deadbear.wartui.core.LogLevel
import racing.deadbear.wartui.core.Radio
import racing.deadbear.wartui.core.Settings
import racing.deadbear.wartui.core.WartuiApp
import racing.deadbear.wartui.core.linkUuids
import racing.deadbear.wartui.core.logTo
import racing.deadbear.wartui.gatt.AndroidStack
import racing.deadbear.wartui.gatt.CoroutineSerial
import racing.deadbear.wartui.gatt.GattDriver
import racing.deadbear.wartui.platform.permissions.AndroidPermissionPlatform
import racing.deadbear.wartui.platform.permissions.AndroidSystemScreens
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PlatformPermissionGate
import racing.deadbear.wartui.platform.permissions.PreferencesAskedStore
import racing.deadbear.wartui.platform.permissions.SystemScreens
import java.io.File

/**
 * The app's object graph, built by hand once per process.
 *
 * The app core lives as long as the process: an activity that is destroyed does not shut it
 * down, so a capture outlives a rotation. It starts with the phone's Bluetooth as its radio, a
 * `Radio` over [GattDriver], whose queue runs in the process's scope. No location feed or
 * settings store is passed yet; the phases of #511 that bring them pass them here.
 */
class WartuiApplication : Application() {
    /** The app core, for every ViewModel. */
    lateinit var core: AppCore
        private set

    /** The runtime permissions, for every ViewModel that asks. */
    lateinit var permissions: PermissionGate
        private set

    /** The system's own screens, for every ViewModel that opens one. */
    lateinit var screens: SystemScreens
        private set

    /** The platform under [permissions], which needs the activity's result launcher. */
    lateinit var androidPermissions: AndroidPermissionPlatform
        private set

    /** [screens], which needs the activity's result launcher and starts its screens from it. */
    lateinit var androidScreens: AndroidSystemScreens
        private set

    override fun onCreate() {
        super.onCreate()
        // Before anything touches the binding: `WartuiApp.start` refuses without it
        // (`crates/wartui-ffi/README.md` § "Packaging").
        Os.setenv("SQLITE_TMPDIR", cacheDir.absolutePath, true)
        logTo(LogcatSink(), LogLevel.INFO)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val uuids = linkUuids()
        val driver =
            GattDriver(
                AndroidStack(this, uuids.id.toInt()),
                CoroutineSerial(scope, Dispatchers.Default, LogcatLog()),
                uuids,
            )
        val radio = Radio(driver)
        driver.attach(radio)
        val app =
            WartuiApp.start(
                AppConfig(
                    capturesDir = File(filesDir, "captures").absolutePath,
                    tempDir = cacheDir.absolutePath,
                    build = HostBuild(BuildConfig.VERSION_NAME, BuildConfig.GIT_COMMIT, null),
                ),
                radio = radio,
                settings = Settings.unsaved(),
                location = null,
                health = null,
            )
        val handle = BindingCoreHandle(app)
        val repository = ModelRepository(handle, scope, Dispatchers.Default)
        core = BindingAppCore(handle, repository, LogcatLog())

        androidPermissions = AndroidPermissionPlatform(this, Dispatchers.Main)
        val gate = PlatformPermissionGate(androidPermissions, PreferencesAskedStore(this))
        permissions = gate
        androidScreens = AndroidSystemScreens(this, gate, Dispatchers.Main)
        screens = androidScreens
    }
}
