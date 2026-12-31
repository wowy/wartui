// The binding end to end from Kotlin: the app core run from intents over a simulated fleet behind
// this build, through an update from a release served on this machine, a capture, its CSV shared and
// an upload refused as test data, then the app core over a radio written here that loops back to
// a simulated bridge, then over settings whose excluded list cannot be read. Also the first example
// a phone developer reads: the loopback driver is shaped as an Android `BluetoothGattCallback`
// adapter is. Nothing here reaches a site off this machine.

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import racing.deadbear.wartui.core.AppConfig
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.CapturesIntent
import racing.deadbear.wartui.core.Completion
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.Heard
import racing.deadbear.wartui.core.HostBuild
import racing.deadbear.wartui.core.HostForm
import racing.deadbear.wartui.core.HostPlatform
import racing.deadbear.wartui.core.JobModel
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.LocationFeed
import racing.deadbear.wartui.core.LocationFix
import racing.deadbear.wartui.core.LogLevel
import racing.deadbear.wartui.core.LogSink
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.Pushed
import racing.deadbear.wartui.core.Radio
import racing.deadbear.wartui.core.RadioDriver
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.ReleaseServer
import racing.deadbear.wartui.core.ScanIntent
import racing.deadbear.wartui.core.SecretStore
import racing.deadbear.wartui.core.SettingChange
import racing.deadbear.wartui.core.Settings
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.SettingsStore
import racing.deadbear.wartui.core.ShareTo
import racing.deadbear.wartui.core.ShareWhat
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.StoredValue
import racing.deadbear.wartui.core.TerritoryPrefs
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.UploadEndpoints
import racing.deadbear.wartui.core.UploadWhich
import racing.deadbear.wartui.core.WartuiApp
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.core.WireSim
import racing.deadbear.wartui.core.logTo
import java.nio.file.Files
import java.nio.file.Path
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.Executors
import kotlin.system.exitProcess

/** The longest any wait takes. */
const val DEADLINE_MS = 30_000L

/**
 * The longest the update takes. It listens 12 s for the nodes before it sends, and a run on a
 * laptop takes 12 s in all, so this leaves a slow runner five times that.
 */
const val UPDATE_DEADLINE_MS = 60_000L

/** The release the app's build names, which `ReleaseServer` serves. */
const val TAG = "v9.9.9"

/** Where the upload sites are: a port nothing listens on, so nothing is sent anywhere. */
const val NOWHERE = "http://127.0.0.1:9"

/** The key the loopback radio knows its one bridge by. */
const val PEER = "loopback"

/** Keeps every log line the library sends. */
class Lines : LogSink {
    val lines = ConcurrentLinkedQueue<String>()

    override fun log(
        level: LogLevel,
        target: String,
        message: String,
    ) {
        lines.add("$level $target $message")
    }
}

/** Settings kept in memory, where an app would use its own storage. */
class MemoryStore : SettingsStore {
    private val values = ConcurrentHashMap<String, StoredValue>()

    override fun get(key: String): StoredValue? = values[key]

    override fun save(changes: List<SettingChange>) {
        changes.forEach { (key, value) -> if (value == null) values.remove(key) else values[key] = value }
    }
}

/** API keys kept in memory, where an app would use the Keystore. */
class MemorySecrets : SecretStore {
    private val values = ConcurrentHashMap<String, String>()

    override fun get(key: String): String? = values[key]

    override fun save(
        key: String,
        value: String?,
    ) {
        if (value == null) values.remove(key) else values[key] = value
    }
}

/**
 * A radio whose one bridge is [sim]. Each request returns at once and is answered later on the
 * `gatt` thread, as a `BluetoothGattCallback` answers on its binder thread.
 */
class LoopbackDriver(
    private val sim: WireSim,
    private val pumps: CoroutineScope,
) : RadioDriver {
    lateinit var radio: Radio
    private val gatt =
        Executors.newSingleThreadExecutor { Thread(it, "gatt").apply { isDaemon = true } }
    private var pumping = false

    private fun answer(
        request: ULong,
        outcome: Completion,
    ) = gatt.execute { radio.completed(request, outcome) }

    override fun pairsOnConnect() = true

    override fun recall(
        request: ULong,
        key: String,
    ) = answer(request, Completion.Recalled(known = false))

    override fun known(request: ULong) = answer(request, Completion.Known(bridges = emptyList()))

    override fun startScan(request: ULong) {
        answer(request, Completion.Done)
        gatt.execute { radio.heard(Heard(peer = PEER, id = sim.id(), name = null, live = true)) }
    }

    override fun stopScan() {}

    override fun connect(
        request: ULong,
        peer: String,
        mayPair: Boolean,
    ) = answer(request, Completion.Connected(made = true))

    override fun abandon(peer: String) {}

    override fun discover(
        request: ULong,
        peer: String,
    ) = answer(request, Completion.Done)

    @Synchronized
    override fun subscribe(
        request: ULong,
        peer: String,
    ) {
        answer(request, Completion.Done)
        if (pumping) return
        pumping = true
        // Each notification's value, as `onCharacteristicChanged` would hand it over.
        pumps.launch {
            while (true) {
                val value = sim.notified() ?: break
                radio.notified(peer, value)
            }
        }
    }

    override fun mtu(peer: String): UShort = 185u

    override fun write(
        request: ULong,
        peer: String,
        bytes: ByteArray,
        withResponse: Boolean,
    ) {
        sim.write(bytes)
        answer(request, Completion.Done)
    }

    override fun isConnected(peer: String) = true

    override fun close(
        peer: String,
        unsubscribe: Boolean,
    ) {}
}

/** Follow [app]'s models until [done] holds for one, within [deadlineMs]. */
suspend fun until(
    app: WartuiApp,
    what: String,
    deadlineMs: Long = DEADLINE_MS,
    done: (AppModel) -> Boolean,
): AppModel =
    withTimeout(deadlineMs) {
        var numbered = app.model()
        while (!done(numbered.value)) {
            numbered = app.nextModel(numbered.seq) ?: error("the app shut down waiting for $what")
        }
        numbered.value
    }

/** Run [work] on [app], then shut it down, a thrown error included, and check its models end. */
suspend fun running(
    app: WartuiApp,
    work: suspend () -> Unit,
) {
    try {
        work()
    } finally {
        withTimeout(DEADLINE_MS) { app.shutdown() }
    }
    check(app.nextModel(app.model().seq) == null) { "models after shutdown" }
}

/** A fix that is synthetic and mid-ocean, taken now on this device's clock. */
fun midOcean() =
    LocationFix(
        lat = 10.0,
        lon = -40.0,
        altMsl = null,
        accuracyM = 5.0,
        atMs = System.currentTimeMillis(),
        mock = false,
    )

/**
 * The app core over a simulated fleet behind this build, run from intents: the territory overlay
 * asking for a key, an API key kept in the secret store, UPDATE bringing the nodes up to this build
 * from a release served on this machine, then a Wi-Fi and Bluetooth scan placed by a pushed fix,
 * its summary, its CSV built for a share and its upload refused as test data.
 */
suspend fun app(dir: Path) =
    ReleaseServer.start(TAG).use { release ->
        val location = LocationFeed()
        val store = MemoryStore()
        val secrets = MemorySecrets()
        val captures = dir.resolve("app-captures")
        val config =
            AppConfig(
                capturesDir = captures.toString(),
                tempDir = dir.toString(),
                dataDir = dir.resolve("app-data").toString(),
                build = HostBuild(hostVersion = "smoke", hostCommit = null, releaseTag = TAG),
                form = HostForm.PHONE,
                platform = HostPlatform.ANDROID,
            )
        val app =
            WartuiApp.startWithFleetBehind(
                config,
                location,
                Settings.open(store, secrets),
                UploadEndpoints(wdgwars = NOWHERE, wigle = NOWHERE),
                release.base(),
            )
        running(app) {
            // The territory overlay with no WDGWars key asks for one, and contacts nothing.
            val prefs = TerritoryPrefs(shown = true, refresh = RefreshAge.THREE_HOURS)
            app.send(WartuiIntent.Map(MapIntent.Territories(prefs)))
            until(app, "the overlay asking for a key") {
                it.map.territory.state == TerritoryState.NEEDS_KEY
            }
            app.send(WartuiIntent.Device(DeviceIntent.Simulate(3u)))
            until(app, "idle on three nodes, offering an update") {
                it.stage == Stage.IDLE && it.device.nodes.size == 3 && it.device.update.offer != null
            }

            // Obviously fake.
            val key = "AAAAAAAAAA"
            app.send(WartuiIntent.Settings(SettingsIntent.SetKey(KeyName.WDGWARS, key)))
            app.send(WartuiIntent.Settings(SettingsIntent.Apply))
            until(app, "the key shown") { it.settings.keys.wdgwars != null }
            check(secrets.get("api-keys.wdgwars") == key) { "the secret store does not hold the key" }
            check(store.get("api-keys.wdgwars") == null) { "the key is in the settings" }

            // A node behind this build is never assigned, so the fleet is brought up to date
            // before it can scan.
            app.send(WartuiIntent.Device(DeviceIntent.Update))
            val updated =
                until(app, "the update", UPDATE_DEADLINE_MS) {
                    it.stage == Stage.IDLE && it.device.update.outcome != null
                }
            val outcome = updated.device.update.outcome
            check(outcome?.line?.text == "3 nodes updated") { "the update: $outcome" }
            app.send(WartuiIntent.Device(DeviceIntent.DismissUpdate))
            until(app, "idle on three nodes, up to date") {
                it.stage == Stage.IDLE &&
                    it.scan.nodesOk == 3u &&
                    it.device.update.outcome == null &&
                    it.device.update.offer == null
            }

            app.send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = true, utcOffsetS = 0)))
            until(app, "the wait for a fix") { it.stage == Stage.WAITING_FOR_FIX }
            check(location.push(midOcean()) == Pushed.TAKEN) { "the fix was refused" }
            until(app, "scanning, placed by the phone") {
                it.stage == Stage.SCANNING &&
                    it.scan.position.text == "pos (phone) ±5 m" &&
                    it.scan.noticePosition == "pos ±5 m" &&
                    it.scan.scansBluetooth &&
                    it.scan.wifiSightings > 0UL
            }
            app.send(WartuiIntent.Scan(ScanIntent.Stop))
            val stopped = until(app, "the summary") { it.stage == Stage.SUMMARY }
            val summary = checkNotNull(stopped.scan.summary) { "the summary stage has no summary" }
            check(summary.written > 0UL) { "the summary: $summary" }
            val bands = summary.uniqueWifiByBand
            check(summary.uniqueWifi > 0UL && summary.wifiSightings > 0UL) { "its Wi-Fi: $summary" }
            check(bands.ghz24 + bands.ghz5 > 0UL) { "its bands: $summary" }
            check(summary.elapsedS < 600UL) { "its length: $summary" }
            // Started with Bluetooth, so its totals are there whatever was heard.
            checkNotNull(summary.bluetooth) { "no Bluetooth totals: $summary" }
            check(summary.sources.isEmpty()) { "only the nodes scanned: $summary" }
            val name = summary.file
            check(Files.exists(captures.resolve(name))) { "no capture named $name" }

            until(app, "the capture listed, stopped") { model ->
                model.captures.rows.any { it.capture == name && !it.running && it.can.shareExport == null }
            }
            app.send(WartuiIntent.Captures(CapturesIntent.PrepareShare(name, ShareWhat.EXPORT, ShareTo.SAVE)))
            val ready =
                until(app, "the share") {
                    it.captures.job is JobModel.ShareReady || it.captures.job is JobModel.Failed
                }
            val job = ready.captures.job
            check(
                job is JobModel.ShareReady &&
                    job.paths.size == 1 &&
                    job.paths[0].endsWith(".csv.gz") &&
                    Path.of(job.paths[0]).startsWith(dir.resolve("shares")) &&
                    Files.isRegularFile(Path.of(job.paths[0])),
            ) { "the share: $job" }

            // A simulated capture is test data, which is never uploaded. This contacts nothing.
            app.send(WartuiIntent.Captures(CapturesIntent.PrepareUpload(UploadWhich.One(name))))
            val refused =
                until(app, "the upload refused") {
                    it.captures.job is JobModel.UploadRefused || it.captures.job is JobModel.UploadConfirm
                }
            val upload = refused.captures.job
            check(
                upload is JobModel.UploadRefused &&
                    !upload.needsKeys &&
                    upload.lines.map { it.text } == listOf("a simulated capture is never uploaded"),
            ) { "the upload: $upload" }
            app.send(WartuiIntent.Scan(ScanIntent.DismissSummary))
            until(app, "idle again") { it.stage == Stage.IDLE }
        }
    }

/**
 * The app core over the loopback radio: the only device nearby connected to, with no device named,
 * and remembered in the settings.
 */
suspend fun loopback(dir: Path) {
    val pumps = CoroutineScope(Dispatchers.Default + SupervisorJob())
    val driver = LoopbackDriver(WireSim.start(3u, 185u), pumps)
    val radio = Radio(driver)
    driver.radio = radio
    val store = MemoryStore()
    val config =
        AppConfig(
            capturesDir = dir.resolve("loopback-captures").toString(),
            tempDir = dir.toString(),
            dataDir = dir.resolve("loopback-data").toString(),
            build = HostBuild(hostVersion = "smoke", hostCommit = null, releaseTag = null),
            form = HostForm.PHONE,
            platform = HostPlatform.ANDROID,
        )
    val app = WartuiApp.start(config, radio, Settings.open(store, MemorySecrets()), null, null)
    try {
        running(app) {
            app.send(WartuiIntent.Device(DeviceIntent.Connect(null)))
            val idle =
                until(app, "idle on three nodes over Bluetooth") {
                    it.stage == Stage.IDLE && it.scan.nodesOk == 3u
                }
            check(idle.link.kind == LinkOver.BLUETOOTH) { "the link: ${idle.link}" }
            // Saved behind the announcement.
            withTimeout(DEADLINE_MS) {
                while (store.get("device.bluetooth-address") != StoredValue.Text(PEER)) delay(50)
            }
        }
    } finally {
        pumps.cancel()
    }
}

/**
 * The app core over settings whose excluded list cannot be read: a store that lost it gives text in
 * its place. No scan can start, since it would record the networks the operator excluded, until
 * they start a new list.
 */
suspend fun unreadableList(dir: Path) {
    val store = MemoryStore()
    val list = "excluded-ssids"
    store.save(listOf(SettingChange(list, StoredValue.Text("unreadable"))))
    val config =
        AppConfig(
            capturesDir = dir.resolve("unreadable-captures").toString(),
            tempDir = dir.toString(),
            dataDir = dir.resolve("unreadable-data").toString(),
            build = HostBuild(hostVersion = "smoke", hostCommit = null, releaseTag = null),
            form = HostForm.PHONE,
            platform = HostPlatform.ANDROID,
        )
    val app = WartuiApp.start(config, null, Settings.open(store, MemorySecrets()), null, null)
    running(app) {
        app.send(WartuiIntent.Device(DeviceIntent.Simulate(3u)))
        val locked = until(app, "idle on three nodes") { it.stage == Stage.IDLE && it.scan.nodesOk == 3u }
        val lock = locked.scan.startLock
        check(lock.wifi != null && lock.wifiBluetooth != null) { "a scan can start: $lock" }
        check(locked.settings.excludedLock != null) { "the list takes changes" }

        app.send(WartuiIntent.Settings(SettingsIntent.StartNewExcluded))
        val asked = until(app, "the question") { it.settings.newExcluded != null }
        val confirm = checkNotNull(asked.settings.newExcluded)
        app.send(WartuiIntent.Settings(SettingsIntent.ConfirmNewExcluded(confirm.ticket)))
        until(app, "Start unlocked") {
            it.scan.startLock.wifi == null &&
                it.scan.startLock.wifiBluetooth == null &&
                it.settings.excludedLock == null
        }
        check(store.get(list) != StoredValue.Text("unreadable")) { "the lost list is still stored" }
    }
}

fun main() {
    try {
        runBlocking {
            val sink = Lines()
            check(logTo(sink, LogLevel.INFO)) { "a log sink was already set" }
            val dir = Files.createTempDirectory("wartui-smoke")
            app(dir)
            loopback(dir)
            unreadableList(dir)
            check(sink.lines.isNotEmpty()) { "the log sink saw nothing" }
        }
    } catch (failure: Throwable) {
        System.err.println("FAILED: $failure")
        exitProcess(1)
    }
    println("OK")
    // The library's runtime threads outlive `main`.
    exitProcess(0)
}
