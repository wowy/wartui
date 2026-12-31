package racing.deadbear.wartui

import android.app.Application
import android.os.Build
import android.os.SystemClock
import android.system.Os
import androidx.datastore.preferences.preferencesDataStoreFile
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.BindingAppCore
import racing.deadbear.wartui.appcore.BindingCoreHandle
import racing.deadbear.wartui.appcore.LogcatBenchLog
import racing.deadbear.wartui.appcore.LogcatLog
import racing.deadbear.wartui.appcore.LogcatSink
import racing.deadbear.wartui.appcore.ModelRepository
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.core.AppConfig
import racing.deadbear.wartui.core.BluetoothFeed
import racing.deadbear.wartui.core.BluetoothResult
import racing.deadbear.wartui.core.CellFeed
import racing.deadbear.wartui.core.CellResult
import racing.deadbear.wartui.core.FeedLoss
import racing.deadbear.wartui.core.Health
import racing.deadbear.wartui.core.HealthFeed
import racing.deadbear.wartui.core.HostBuild
import racing.deadbear.wartui.core.HostForm
import racing.deadbear.wartui.core.HostPlatform
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.LocationFeed
import racing.deadbear.wartui.core.LocationFix
import racing.deadbear.wartui.core.LogLevel
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.Radio
import racing.deadbear.wartui.core.Settings
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.SourceTally
import racing.deadbear.wartui.core.UsbPorts
import racing.deadbear.wartui.core.WartuiApp
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.core.WifiFeed
import racing.deadbear.wartui.core.WifiResult
import racing.deadbear.wartui.core.linkUuids
import racing.deadbear.wartui.core.logTo
import racing.deadbear.wartui.core.sourceReportEveryMs
import racing.deadbear.wartui.gatt.AndroidStack
import racing.deadbear.wartui.gatt.CoroutineSerial
import racing.deadbear.wartui.gatt.GattDriver
import racing.deadbear.wartui.platform.files.AndroidFileLauncher
import racing.deadbear.wartui.platform.health.AndroidBatterySource
import racing.deadbear.wartui.platform.health.HealthPump
import racing.deadbear.wartui.platform.health.HealthReader
import racing.deadbear.wartui.platform.health.HealthSink
import racing.deadbear.wartui.platform.location.AndroidLocationSource
import racing.deadbear.wartui.platform.location.LocationPump
import racing.deadbear.wartui.platform.location.LocationSink
import racing.deadbear.wartui.platform.map.KeptStreets
import racing.deadbear.wartui.platform.map.MapLibreOfflineRegions
import racing.deadbear.wartui.platform.map.MapPrefsWatch
import racing.deadbear.wartui.platform.map.StreetsKeeper
import racing.deadbear.wartui.platform.map.TileCache
import racing.deadbear.wartui.platform.permissions.AndroidPermissionPlatform
import racing.deadbear.wartui.platform.permissions.AndroidSystemScreens
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PlatformPermissionGate
import racing.deadbear.wartui.platform.permissions.PreferencesAskedStore
import racing.deadbear.wartui.platform.permissions.PreferencesSkippedMessages
import racing.deadbear.wartui.platform.permissions.SkippedMessages
import racing.deadbear.wartui.platform.permissions.SystemPrompts
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.prefs.DataStorePhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhoneSourcesSync
import racing.deadbear.wartui.platform.prefs.StreetsSync
import racing.deadbear.wartui.platform.prefs.TerritorySync
import racing.deadbear.wartui.platform.prefs.UnitsSync
import racing.deadbear.wartui.platform.prefs.phonePrefsStore
import racing.deadbear.wartui.platform.store.Boot
import racing.deadbear.wartui.platform.store.FileSettingsStore
import racing.deadbear.wartui.platform.store.KeystoreSecretStore
import racing.deadbear.wartui.platform.store.SettingsGate
import racing.deadbear.wartui.platform.store.SettingsGateState
import racing.deadbear.wartui.platform.usb.AndroidUsbHost
import racing.deadbear.wartui.platform.usb.BindingPortsSink
import racing.deadbear.wartui.platform.usb.PlatformUsbGate
import racing.deadbear.wartui.platform.usb.UsbAutoConnect
import racing.deadbear.wartui.platform.usb.UsbGate
import racing.deadbear.wartui.service.AndroidBuzz
import racing.deadbear.wartui.service.AndroidServiceStarter
import racing.deadbear.wartui.service.CaptureServiceController
import racing.deadbear.wartui.service.LinkBuzzer
import racing.deadbear.wartui.service.ServiceNotifications
import racing.deadbear.wartui.service.ServiceNotifier
import racing.deadbear.wartui.source.AndroidBluetoothScanner
import racing.deadbear.wartui.source.AndroidCellScanner
import racing.deadbear.wartui.source.AndroidWifiScanner
import racing.deadbear.wartui.source.BluetoothPacing
import racing.deadbear.wartui.source.BluetoothPump
import racing.deadbear.wartui.source.BluetoothSink
import racing.deadbear.wartui.source.CaptureBluetooth
import racing.deadbear.wartui.source.CellPacing
import racing.deadbear.wartui.source.CellPump
import racing.deadbear.wartui.source.CellSink
import racing.deadbear.wartui.source.ScanThrottle
import racing.deadbear.wartui.source.WifiPacing
import racing.deadbear.wartui.source.WifiPump
import racing.deadbear.wartui.source.WifiSink
import racing.deadbear.wartui.ui.map.MAP_LOG_TAG
import racing.deadbear.wartui.ui.map.MapLibreSetup
import racing.deadbear.wartui.ui.map.TerritoryTileReader
import java.io.File
import kotlin.time.Duration.Companion.milliseconds

/**
 * The app's object graph, built by hand once per process.
 *
 * The app core lives as long as the process: an activity that is destroyed does not shut it
 * down, so a capture outlives a rotation. It starts only once the settings open ([settings]),
 * over the phone's Bluetooth as its radio, a `Radio` over [GattDriver], whose queue runs in the
 * process's scope, over the phone's USB port, which [usb] offers a device on, and over the phone's
 * location, health, Wi-Fi scans, Bluetooth scans and cell towers, which the pumps feed once it runs.
 * Once it runs, the capture service follows its model, the link-drop buzz watches it, the
 * operator's units, `phone Wi-Fi`, `phone Bluetooth`, `phone cell`, streets switch and territory
 * preferences are sent to it, the streets keep it orders runs, and a device on USB that Android
 * already lets the app use is connected. The saved and kept street tiles are deleted whenever
 * streets are off.
 */
class WartuiApplication : Application() {
    /** The settings, and the app core once they open, for the activity. */
    lateinit var settings: SettingsGate<Settings>
        private set

    /** The runtime permissions, for every ViewModel that asks. */
    lateinit var permissions: PermissionGate
        private set

    /**
     * The location request an operator's action makes, for every ViewModel with such an action,
     * after the message saying why, which the shell shows.
     */
    lateinit var prompter: LocationPrompter
        private set

    /**
     * The messages saying why before Android's permission dialogs that the operator answered NO
     * THANKS, for the prompters that show them and the Settings tab, which shows them again.
     */
    lateinit var skippedMessages: SkippedMessages
        private set

    /**
     * The notification request a capture's start and an update's confirm make, after the message
     * saying why, which the shell shows.
     */
    lateinit var notifications: NotificationPrompter
        private set

    /**
     * The Bluetooth request the Device tab's FIND DEVICES, a tap on a device and TRY AGAIN make,
     * and START WIFI + BT with `phone Bluetooth` on, after the message saying why, which the shell
     * shows.
     */
    lateinit var bluetooth: BluetoothPrompter
        private set

    /** Whether the capture running takes its Bluetooth from the phone, for the Scan tab. */
    val captureBluetooth = CaptureBluetooth()

    /** The phone's own preferences. */
    lateinit var phonePrefs: PhonePrefs
        private set

    /** The street tiles the map keeps, for the Map tab, which clears them once its grid loads. */
    lateinit var tileCache: TileCache
        private set

    /** The streets keep, for the Settings tab, whose `map` page reads what the phone holds. */
    lateinit var streetsKeeper: StreetsKeeper
        private set

    /** The saved and kept streets' one owner: [tileCache] and [streetsKeeper]. */
    private lateinit var streets: KeptStreets

    /** The service's notification, a capture's or an update's, for the service that shows it. */
    lateinit var notices: ServiceNotifications
        private set

    /** What starts the service, which also hears when the service is refused. */
    lateinit var serviceStarter: AndroidServiceStarter
        private set

    /** Android's Wi-Fi scan throttle, for the Settings tab's `phone Wi-Fi`. */
    lateinit var scanThrottle: ScanThrottle
        private set

    /** Whether the phone has a cellular radio, for the Settings tab. Fixed for the phone's life. */
    var cellRadio: Boolean = false
        private set

    /** The system's own screens, for every ViewModel that opens one. */
    lateinit var screens: SystemScreens
        private set

    /** The device on the phone's USB port, for the Device tab. */
    lateinit var usb: UsbGate
        private set

    /** The platform under [usb], which reads the grants again as the activity resumes. */
    lateinit var usbHost: AndroidUsbHost
        private set

    /** The platform under [permissions], which needs the activity's result launcher. */
    lateinit var androidPermissions: AndroidPermissionPlatform
        private set

    /** [screens], which needs the activity's result launcher and starts its screens from it. */
    lateinit var androidScreens: AndroidSystemScreens
        private set

    /** Share and Save to for the Captures tab, which needs the activity's result launcher. */
    lateinit var androidFiles: AndroidFileLauncher
        private set

    override fun onCreate() {
        super.onCreate()
        // Before anything touches the binding: `WartuiApp.start` refuses without it
        // (`crates/wartui-ffi/README.md` § "Packaging").
        Os.setenv("SQLITE_TMPDIR", cacheDir.absolutePath, true)
        // A bench build reads the library's debug lines, which time the territory fetches and
        // reads. The library bridges no `log`, so ureq's lines, which carry a request's box and
        // keys, never arrive at any level (`crates/wartui-ffi/src/log.rs`), and the library's own lines
        // name a camera by its zoom alone. Debug lines are many, so only a bench build asks for them.
        logTo(LogcatSink(), if (BuildConfig.BENCH) LogLevel.DEBUG else LogLevel.INFO)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

        androidPermissions = AndroidPermissionPlatform(this, Dispatchers.Main)
        val prompts = SystemPrompts()
        val gate = PlatformPermissionGate(androidPermissions, PreferencesAskedStore(this), prompts)
        permissions = gate
        skippedMessages = PreferencesSkippedMessages(this)
        prompter = LocationPrompter(gate, skippedMessages)
        notifications = NotificationPrompter(gate, skippedMessages)
        bluetooth = BluetoothPrompter(gate, skippedMessages)
        // The store's file is read and written on its scope, so that scope runs on the I/O pool.
        val prefsScope = CoroutineScope(scope.coroutineContext + Dispatchers.IO)
        phonePrefs =
            DataStorePhonePrefs(
                phonePrefsStore(prefsScope) { preferencesDataStoreFile(PHONE_PREFS) },
                prefsScope,
                LogcatLog(),
            )
        // The tile cache follows the map preferences, and its tiles go whenever streets are off,
        // whether or not a core runs. It keeps the streets the core orders once one runs.
        streets =
            KeptStreets(MapLibreOfflineRegions(this, Dispatchers.Main, Dispatchers.IO, LogcatLog(MAP_LOG_TAG)), LogcatLog(MAP_LOG_TAG))
        tileCache = streets
        streetsKeeper = streets
        // What the phone holds is read once MapLibre is set up for a map or a clear, not at start.
        MapLibreSetup.onSetUp = { scope.launch { streets.refreshHeld() } }
        MapPrefsWatch(phonePrefs, tileCache, scope)
        notices = ServiceNotifications(this, Dispatchers.Main)
        serviceStarter = AndroidServiceStarter(this, LogcatLog())
        androidScreens = AndroidSystemScreens(this, gate, prompts, Dispatchers.Main)
        screens = androidScreens
        androidFiles = AndroidFileLauncher(this, "$packageName.files", Dispatchers.Main, Dispatchers.IO, LogcatLog())

        // The app's private storage, where SQLite's WAL behaves; a share exposes this directory
        // alone (`res/xml/file_paths.xml`).
        val captures = File(filesDir, "captures").apply { mkdirs() }
        val location = LocationFeed()
        val health = HealthFeed()
        val usbPorts = UsbPorts()
        val wifiScanner = AndroidWifiScanner(this)
        scanThrottle = wifiScanner
        val wifi = WifiFeed(Build.MODEL, wifiScanner.bands())
        val bluetoothFeed = BluetoothFeed(Build.MODEL, "Bluetooth LE")
        val cellScanner = AndroidCellScanner(this)
        cellRadio = cellScanner.hasCellular
        // With no radio the core gets no cell source, so no capture shows or stores one.
        val cell = if (cellRadio) CellFeed(Build.MODEL, cellScanner.technologies()) else null
        val secrets = KeystoreSecretStore(File(filesDir, "api-keys"), KEY_ALIAS, LogcatLog())
        val store = FileSettingsStore(File(filesDir, SETTINGS_FILE), LogcatLog())
        settings =
            SettingsGate(
                file = File(filesDir, SETTINGS_FILE),
                secrets = secrets,
                boot =
                    object : Boot<Settings> {
                        override fun settings(): Settings = Settings.open(store, secrets)

                        override fun core(settings: Settings): AppCore =
                            startCore(scope, captures, settings, location, health, usbPorts, wifi, bluetoothFeed, cell)
                    },
                io = Dispatchers.IO,
            )
        // Asked for at each tile: the core starts once the settings open, on a thread of its own.
        MapLibreSetup.territories = TerritoryTileReader { z, x, y -> openCore()?.territoryTile(z, x, y) }
        // Before the core starts, so the gate's first reading of the port comes before any link.
        usbHost = AndroidUsbHost(this, LogcatLog())
        usb = PlatformUsbGate(usbHost, BindingPortsSink(usbPorts), prompts, ::linkIsUsb, scope)
        // Off the main thread: the settings file's read and the keys' decryption come before the
        // first frame otherwise. The activity draws nothing until the gate opens or refuses.
        scope.launch { settings.open() }

        scope.launch {
            val core = settings.opened()
            LocationPump(
                source = AndroidLocationSource(this@WartuiApplication, Dispatchers.IO),
                sink = location.asSink(),
                permissions = gate.state,
                models = core.models,
                wallNow = System::currentTimeMillis,
                elapsedNow = SystemClock::elapsedRealtimeNanos,
                scope = scope,
            )
            // A release ships a debug build, so only the bench flag keeps the bench's lines out of it.
            val bench = if (BuildConfig.BENCH) LogcatBenchLog() else NoBenchLog
            val reportEvery = (sourceReportEveryMs() / 2u).toLong().milliseconds
            WifiPump(
                scanner = wifiScanner,
                sink = wifi.asSink(),
                permissions = gate.state,
                wallNow = System::currentTimeMillis,
                elapsedNowMicros = { SystemClock.elapsedRealtimeNanos() / NANOS_PER_MICRO },
                bench = bench,
                pacing = WifiPacing(reportEvery),
                scope = scope,
            )
            BluetoothPump(
                scanner = AndroidBluetoothScanner(this@WartuiApplication),
                sink = bluetoothFeed.asSink(),
                permissions = gate.state,
                wallNow = System::currentTimeMillis,
                elapsedNowMicros = { SystemClock.elapsedRealtimeNanos() / NANOS_PER_MICRO },
                bench = bench,
                pacing = BluetoothPacing(reportEvery),
                scope = scope,
            )
            if (cell != null) {
                CellPump(
                    scanner = cellScanner,
                    sink = cell.asSink(),
                    permissions = gate.state,
                    wallNow = System::currentTimeMillis,
                    elapsedNowMs = SystemClock::elapsedRealtime,
                    bench = bench,
                    pacing = CellPacing(reportEvery),
                    scope = scope,
                )
            }
            HealthPump(HealthReader(AndroidBatterySource(this@WartuiApplication)), health.asSink(), core.models, scope)
            CaptureServiceController(
                models = core.models,
                permissions = gate.state,
                starter = serviceStarter,
                notifier = ServiceNotifier(core.models, notices),
                scope = scope,
            )
            LinkBuzzer(core.models, phonePrefs, AndroidBuzz(this@WartuiApplication, LogcatLog()), scope)
            UnitsSync(phonePrefs, core, scope)
            PhoneSourcesSync(phonePrefs, core, scope)
            TerritorySync(phonePrefs, core, scope)
            StreetsSync(phonePrefs, core, scope)
            // In the app's scope, so leaving Settings does not end a keep.
            scope.launch { streets.follow(core.models.map { it.map.streets.order }) { core.send(WartuiIntent.Map(it)) } }
            UsbAutoConnect(usbHost, usb, core, scope)
        }
    }

    /** Whether the app core's link is over USB, up or down. Not while no core runs. */
    private fun linkIsUsb(): Boolean = openCore()?.let { it.models.value.link.kind == LinkOver.USB } ?: false

    /** The app core, null while none runs. */
    private fun openCore(): AppCore? = (settings.state.value as? SettingsGateState.Open)?.core

    private fun startCore(
        scope: CoroutineScope,
        captures: File,
        settings: Settings,
        location: LocationFeed,
        health: HealthFeed,
        usb: UsbPorts,
        wifi: WifiFeed,
        bluetooth: BluetoothFeed,
        cell: CellFeed?,
    ): AppCore {
        val uuids = linkUuids()
        val driver =
            GattDriver(
                AndroidStack(this),
                CoroutineSerial(scope, Dispatchers.Default, LogcatLog()),
                uuids,
            )
        val radio = Radio(driver)
        driver.attach(radio)
        val app =
            WartuiApp.start(
                AppConfig(
                    capturesDir = captures.absolutePath,
                    tempDir = cacheDir.absolutePath,
                    // Not the cache directory: Android may empty it under an open connection.
                    dataDir = filesDir.absolutePath,
                    build = HostBuild(BuildConfig.VERSION_NAME, BuildConfig.GIT_COMMIT, BuildConfig.RELEASE_TAG),
                    form = HostForm.PHONE,
                    platform = HostPlatform.ANDROID,
                ),
                radio = radio,
                settings = settings,
                location = location,
                health = health,
                usb = usb,
                wifi = wifi,
                bluetooth = bluetooth,
                cell = cell,
            )
        val handle = BindingCoreHandle(app)
        val repository = ModelRepository(handle, scope, Dispatchers.Default)
        return BindingAppCore(handle, repository, LogcatLog())
    }

    private companion object {
        const val SETTINGS_FILE = "wartui.toml"
        const val PHONE_PREFS = "phone_prefs"
        const val KEY_ALIAS = "wartui-api-keys"
        const val NANOS_PER_MICRO = 1_000L
    }
}

private fun LocationFeed.asSink() =
    object : LocationSink {
        override fun push(fix: LocationFix) {
            // What the feed made of it shows in its state, which the view words.
            this@asSink.push(fix)
        }

        override fun lost(why: FeedLoss) = this@asSink.lost(why)
    }

private fun HealthFeed.asSink() =
    object : HealthSink {
        override fun set(health: Health) = this@asSink.set(health)
    }

private fun WifiFeed.asSink() =
    object : WifiSink {
        // What the feed made of each push shows in its tally and its counts, which the view words.
        override fun push(results: List<WifiResult>): SourceTally = this@asSink.push(results)

        override fun report(state: SourceReport) = this@asSink.report(state)

        override fun scanning(): Boolean = this@asSink.scanning()

        override suspend fun nextScanning(was: Boolean): Boolean = this@asSink.nextScanning(was)
    }

private fun BluetoothFeed.asSink() =
    object : BluetoothSink {
        // As the Wi-Fi feed's: the tally and the counts say what became of each push.
        override fun push(results: List<BluetoothResult>): SourceTally = this@asSink.push(results)

        override fun report(state: SourceReport) = this@asSink.report(state)

        override fun scanning(): Boolean = this@asSink.scanning()

        override suspend fun nextScanning(was: Boolean): Boolean = this@asSink.nextScanning(was)
    }

private fun CellFeed.asSink() =
    object : CellSink {
        // As the Wi-Fi feed's: the tally and the counts say what became of each push.
        override fun push(results: List<CellResult>): SourceTally = this@asSink.push(results)

        override fun report(state: SourceReport) = this@asSink.report(state)

        override fun scanning(): Boolean = this@asSink.scanning()

        override suspend fun nextScanning(was: Boolean): Boolean = this@asSink.nextScanning(was)
    }
