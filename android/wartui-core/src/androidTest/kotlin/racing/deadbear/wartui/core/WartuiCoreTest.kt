package racing.deadbear.wartui.core

import android.system.Os
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertInstanceOf
import org.junit.jupiter.api.assertNotNull
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue

/** The longest any wait takes. */
const val DEADLINE_MS = 30_000L

/**
 * The shipped binding on ART, through JNA, with no `testing` feature: the library loads, the app
 * core saves a settings edit through a store written in Kotlin and reads it back, and it runs a
 * capture from intents, builds its CSV for a share, offers no update to a current fleet, and a log sink hears it.
 */
class WartuiCoreTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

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

    private fun appConfig(captures: File) =
        AppConfig(
            capturesDir = captures.absolutePath,
            tempDir = context.cacheDir.absolutePath,
            dataDir = captures.resolveSibling("${captures.name}-data").absolutePath,
            build = HostBuild(hostVersion = "android-test", hostCommit = null, releaseTag = null),
            form = HostForm.PHONE,
            platform = HostPlatform.ANDROID,
        )

    /** A directory for captures under the app's files, none there before. */
    private fun freshCaptures(name: String): File = File(context.filesDir, name).also { it.deleteRecursively() }

    /** An app over the simulator, its captures in [captures], with no radio and no health feed. */
    private fun simulating(
        captures: File,
        location: LocationFeed? = null,
        settings: Settings = Settings.unsaved(),
    ): WartuiApp {
        // An app sets it before it starts the app core; the test process starts with none.
        Os.setenv("SQLITE_TMPDIR", context.cacheDir.absolutePath, true)
        return WartuiApp.start(appConfig(captures), null, settings, location, null)
    }

    /** A fix that is synthetic and mid-ocean, taken now on this device's clock. */
    private fun midOcean() =
        LocationFix(
            lat = 10.0,
            lon = -40.0,
            altMsl = null,
            accuracyM = 5.0,
            atMs = System.currentTimeMillis(),
            mock = false,
        )

    /**
     * Run [block] with no temporary directory named, then restore what the process had. The
     * variables are process-wide, so a test that clears them leaves the next test's to chance
     * unless it puts them back.
     */
    private inline fun <T> withoutTempDirs(block: () -> T): T {
        val saved = listOf("SQLITE_TMPDIR", "TMPDIR").associateWith { Os.getenv(it) }
        saved.keys.forEach { Os.unsetenv(it) }
        try {
            return block()
        } finally {
            saved.forEach { (name, value) ->
                if (value == null) Os.unsetenv(name) else Os.setenv(name, value, true)
            }
        }
    }

    /** Follow [app]'s models until [done] holds for one, within the deadline. */
    private suspend fun until(
        app: WartuiApp,
        what: String,
        done: (AppModel) -> Boolean,
    ): AppModel =
        withTimeout(DEADLINE_MS) {
            var numbered = app.model()
            while (!done(numbered.value)) {
                numbered = app.nextModel(numbered.seq) ?: error("the app shut down waiting for $what")
            }
            numbered.value
        }

    /** Run [work] on [app], then shut it down, a thrown error included. */
    private suspend fun running(
        app: WartuiApp,
        work: suspend () -> Unit,
    ) {
        try {
            work()
        } finally {
            withTimeout(DEADLINE_MS) { app.shutdown() }
        }
    }

    /**
     * Scan Wi-Fi with no position source, which holds the scan for no fix, then stop: the
     * capture's file name.
     */
    private suspend fun scannedAndStopped(app: WartuiApp): String {
        app.send(WartuiIntent.Device(DeviceIntent.Simulate(3u)))
        until(app, "idle on three nodes") { it.stage == Stage.IDLE && it.scan.nodesOk == 3u }
        app.send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = false, utcOffsetS = 0)))
        until(app, "scanning") { it.stage == Stage.SCANNING && it.scan.wifiSightings > 0UL }
        app.send(WartuiIntent.Scan(ScanIntent.Stop))
        val stopped = until(app, "the summary") { it.stage == Stage.SUMMARY }
        val summary = stopped.scan.summary
        assertNotNull(summary, "the summary stage has no summary")
        assertTrue(summary.written > 0UL, "no rows were written")
        return summary.file
    }

    @Test
    fun `library loads when run on art`() {
        assertEquals("f2410001-d870-4eb6-a5a0-ed645732a877", linkUuids().service)
    }

    @Test
    fun `settings keep an edit made through the app core when store is kotlin`() =
        runBlocking {
            val store = MemoryStore()
            val secrets = MemorySecrets()
            val captures = freshCaptures("captures-settings")
            val app = simulating(captures, settings = Settings.open(store, secrets))
            running(app) {
                // A list edit saves at once, with no device.
                app.send(WartuiIntent.Settings(SettingsIntent.AddExcluded("example-network")))
                until(app, "the list in force") { it.settings.excluded == listOf("example-network") }
                // A phone row's step saves it through the store by itself.
                app.send(WartuiIntent.Settings(SettingsIntent.Step(SettingsRow.WAIT_FOR_FIX, 1)))
                until(app, "the save") { it.notice?.line?.text == "gps wait from the next scan" }
            }
            assertEquals(StoredValue.Texts(listOf("example-network")), store.get("excluded-ssids"))
            assertEquals(StoredValue.Flag(false), store.get("gps.wait-for-fix"))

            // Read back through the store's `get`.
            val second = simulating(captures, settings = Settings.open(store, secrets))
            running(second) {
                val settings = second.model().value.settings
                assertEquals(listOf("example-network"), settings.excluded)
                val wait = settings.rows.find { it.row == SettingsRow.WAIT_FOR_FIX }
                assertNotNull(wait, "no wait-for-fix row in ${settings.rows}")
                assertEquals("off", wait.value.text)
            }
        }

    @Test
    fun `app builds a csv for a share when temporary directory is named`() =
        runBlocking {
            // Building the CSV sorts through SQLite's temporary files, in the directory the app names.
            val captures = freshCaptures("captures-shared")
            val app = simulating(captures)
            running(app) {
                val name = scannedAndStopped(app)
                until(app, "the capture listed, stopped") { model ->
                    model.captures.rows.any { it.capture == name && !it.running && it.can.shareExport == null }
                }
                app.send(WartuiIntent.Captures(CapturesIntent.PrepareShare(name, ShareWhat.EXPORT, ShareTo.SAVE)))
                val ready =
                    until(app, "the share") {
                        it.captures.job is JobModel.ShareReady || it.captures.job is JobModel.Failed
                    }
                val job = assertInstanceOf<JobModel.ShareReady>(ready.captures.job)
                assertEquals(ShareTo.SAVE, job.to)
                // Gzipped, under the temporary directory's shares.
                assertEquals(1, job.paths.size, "the share holds ${job.paths}")
                val gz = File(job.paths[0])
                assertTrue(gz.name.endsWith(".csv.gz"), "the share holds $gz")
                assertTrue(gz.startsWith(File(context.cacheDir, "shares")), "the share holds $gz")
                assertTrue(gz.isFile, "no CSV at $gz")
            }
        }

    @Test
    fun `log sink hears the library when a capture runs`() =
        runBlocking {
            val sink = Lines()
            assertTrue(logTo(sink, LogLevel.DEBUG), "a log sink was already set")
            val app = simulating(freshCaptures("captures-logged"))
            running(app) {
                app.send(WartuiIntent.Device(DeviceIntent.Simulate(1u)))
                until(app, "a log line") { sink.lines.isNotEmpty() }
            }
            assertTrue(sink.lines.isNotEmpty(), "the log sink heard nothing")
        }

    @Test
    fun `app offers no update when simulated fleet is current`() =
        runBlocking {
            val app = simulating(freshCaptures("captures-current"))
            running(app) {
                app.send(WartuiIntent.Device(DeviceIntent.Simulate(3u)))
                val idle = until(app, "idle on three nodes") { it.stage == Stage.IDLE && it.scan.nodesOk == 3u }
                assertNull(idle.device.update.offer, "the offer: ${idle.device.update.offer}")
                app.send(WartuiIntent.Device(DeviceIntent.Update))
                // UPDATE with nothing behind says so, and starts nothing.
                val told =
                    until(app, "the notice") {
                        it.notice?.line?.text == "the device and its nodes are up to date"
                    }
                assertEquals(Stage.IDLE, told.stage)
                assertNull(told.device.update.running, "the update ran: ${told.device.update.running}")
                assertNull(told.device.update.outcome, "the outcome: ${told.device.update.outcome}")
            }
        }

    @Test
    fun `app scans on the simulator when driven by intents`() =
        runBlocking {
            val captures = freshCaptures("captures-test")
            val location = LocationFeed()
            val app = simulating(captures, location)
            running(app) {
                app.send(WartuiIntent.Device(DeviceIntent.Simulate(3u)))
                until(app, "idle on three nodes") { it.stage == Stage.IDLE && it.scan.nodesOk == 3u }
                app.send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = true, utcOffsetS = 0)))
                until(app, "the wait for a fix") { it.stage == Stage.WAITING_FOR_FIX }
                assertEquals(Pushed.TAKEN, location.push(midOcean()))
                until(app, "scanning, placed by the phone") {
                    it.stage == Stage.SCANNING &&
                        it.scan.position.text == "pos (phone) ±5 m" &&
                        it.scan.noticePosition == "pos ±5 m" &&
                        it.scan.wifiSightings > 0UL
                }
                app.send(WartuiIntent.Scan(ScanIntent.Stop))
                val stopped = until(app, "the summary") { it.stage == Stage.SUMMARY }
                val summary = stopped.scan.summary
                assertNotNull(summary, "the summary stage has no summary")
                assertTrue(summary.written > 0UL, "no rows were written")
                val file = File(captures, summary.file)
                assertTrue(file.isFile, "no capture at $file")
            }
        }

    @Test
    fun `app refuses to start when no temporary directory is set`() =
        runBlocking {
            // A share's CSV and an upload go through temporary files, so the app core refuses to
            // start until the app names their directory.
            withoutTempDirs {
                val captures = freshCaptures("captures-refused")

                fun start() = WartuiApp.start(appConfig(captures), null, Settings.unsaved(), null, null)
                val refused =
                    try {
                        val started = start()
                        withTimeout(DEADLINE_MS) { started.shutdown() }
                        null
                    } catch (error: AppException.NoTempDir) {
                        error
                    }
                assertNotNull(refused, "the app started with no temporary directory")

                Os.setenv("SQLITE_TMPDIR", context.cacheDir.absolutePath, true)
                val app = start()
                withTimeout(DEADLINE_MS) { app.shutdown() }
            }
        }
}
