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
import racing.deadbear.wartui.core.Settings
import racing.deadbear.wartui.core.WartuiApp
import racing.deadbear.wartui.core.logTo
import java.io.File

/**
 * The app's object graph, built by hand once per process.
 *
 * The app core lives as long as the process: an activity that is destroyed does not shut it
 * down, so a capture outlives a rotation. No radio, location feed or settings store is passed yet;
 * the phases of #511 that bring them pass them here.
 */
class WartuiApplication : Application() {
    /** The app core, for every ViewModel. */
    lateinit var core: AppCore
        private set

    override fun onCreate() {
        super.onCreate()
        // Before anything touches the binding: `WartuiApp.start` refuses without it
        // (`crates/wartui-ffi/README.md` § "Packaging").
        Os.setenv("SQLITE_TMPDIR", cacheDir.absolutePath, true)
        logTo(LogcatSink(), LogLevel.INFO)
        val app =
            WartuiApp.start(
                AppConfig(
                    capturesDir = File(filesDir, "captures").absolutePath,
                    tempDir = cacheDir.absolutePath,
                    build = HostBuild(BuildConfig.VERSION_NAME, BuildConfig.GIT_COMMIT, null),
                ),
                radio = null,
                settings = Settings.unsaved(),
                location = null,
                health = null,
            )
        val handle = BindingCoreHandle(app)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val repository = ModelRepository(handle, scope, Dispatchers.Default)
        core = BindingAppCore(handle, repository, LogcatLog())
    }
}
