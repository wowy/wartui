package racing.deadbear.wartui.core

import android.system.Os
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertNotNull
import java.io.File
import java.util.concurrent.ConcurrentLinkedQueue

/** The longest any wait takes. */
const val DEADLINE_MS = 30_000L

/** The shipped binding on ART, through JNA, with no `testing` feature. */
class WartuiCoreTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    /** Settings kept in memory, where an app would use its own storage. */
    class MemoryStore : SettingsStore {
        @Volatile var text: String? = null

        override fun load(): String? = text

        override fun save(
            text: String,
            secret: Boolean,
        ) {
            this.text = text
        }

        override fun place(): String = "memory"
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

    private fun capture(db: File) =
        CaptureConfig(
            dbPath = db.absolutePath,
            notes = null,
            recordRaw = false,
            build = HostBuild(hostVersion = "android-test", hostCommit = null, releaseTag = null),
        )

    private fun appConfig(captures: File) =
        AppConfig(
            capturesDir = captures.absolutePath,
            tempDir = context.cacheDir.absolutePath,
            filesDir = File(context.filesDir, "${captures.name}-files").absolutePath,
            build = HostBuild(hostVersion = "android-test", hostCommit = null, releaseTag = null),
        )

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

    /** A capture's file under the app's files, none there before. */
    private fun freshDb(name: String): File =
        File(context.filesDir, name).also { db ->
            listOf("", "-wal", "-shm").forEach { File(db.path + it).delete() }
        }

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

    /** Follow [session]'s views until [done] holds for one, within the deadline. */
    private suspend fun until(
        session: Session,
        what: String,
        done: (View) -> Boolean,
    ): View =
        withTimeout(DEADLINE_MS) {
            val ended = "the capture ended waiting for $what"
            var viewed = session.nextView(0UL) ?: error(ended)
            while (!done(viewed.view)) {
                viewed = session.nextView(viewed.seq) ?: error(ended)
            }
            viewed.view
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

    @Test
    fun `library loads when run on art`() {
        assertEquals("f2410001-d870-4eb6-a5a0-ed645732a877", linkUuids().service)
    }

    @Test
    fun `settings keep an edit when store is kotlin`() {
        val store = MemoryStore()
        val settings = Settings.open(store, null)
        val saved = settings.saved()
        val edit =
            SettingsEdit(
                rememberBridge = saved.rememberBridge,
                waitForFix = saved.waitForFix,
                apiKeys = saved.apiKeys,
                excludedSsids = listOf("example-network"),
            )
        val outcome = settings.save(edit)
        assertTrue(outcome is Saved.At, "the save came to $outcome")
        assertTrue(store.text?.contains("example-network") == true, "the store holds ${store.text}")
        // Read back through the store's `load`.
        assertEquals(listOf("example-network"), Settings.open(store, null).saved().excludedSsids)
    }

    @Test
    fun `capture exports when app names a temporary directory`() =
        runBlocking {
            // An export sorts through temporary files, so it refuses until the app names their
            // directory.
            withoutTempDirs {
                val db = freshDb("simulated.db")
                val location = LocationFeed()
                val session =
                    Session.start(
                        capture(db),
                        Link.simulated(3u),
                        Settings.unsaved(),
                        PositionSources(bridgeReceiver = false, location = location, fixed = null),
                        null,
                    )
                until(session, "three nodes") { it.nodes.size == 3 }
                assertEquals(Pushed.TAKEN, location.push(midOcean()))
                until(session, "three nodes heard, placed") { view ->
                    view.position.located && view.nodes.size == 3 && view.nodes.all { it.sightings > 0UL }
                }
                val end = withTimeout(DEADLINE_MS) { session.stop() }
                assertTrue(end.written > 0UL, "no rows were written")

                val csv = File(context.cacheDir, "simulated.csv")
                // Gzipped, under the name with `.gz` added.
                val gz = File(context.cacheDir, "simulated.csv.gz").also { it.delete() }

                suspend fun export() =
                    withTimeout(DEADLINE_MS) {
                        exportWigleCsv(
                            Settings.unsaved(),
                            db.absolutePath,
                            csv.absolutePath,
                            ExportOptions(),
                            "android-test",
                        )
                    }
                val refused =
                    try {
                        export()
                        null
                    } catch (error: ExportException.NoTemporaryDirectory) {
                        error
                    }
                assertNotNull(refused, "the export ran with no temporary directory")
                assertFalse(gz.exists(), "the refused export wrote $gz")

                Os.setenv("SQLITE_TMPDIR", context.cacheDir.absolutePath, true)
                val exported = export()
                assertEquals(listOf(gz.absolutePath), exported.files)
                assertTrue(gz.isFile, "no export at $gz")
                assertTrue(exported.rows > 0UL, "the export wrote no rows")
                assertEquals(3, exported.nodes.size)
            }
        }

    @Test
    fun `log sink hears the library when a capture runs`() =
        runBlocking {
            val sink = Lines()
            assertTrue(logTo(sink, LogLevel.DEBUG), "a log sink was already set")
            val session =
                Session.start(
                    capture(freshDb("logged.db")),
                    Link.simulated(1u),
                    Settings.unsaved(),
                    PositionSources(bridgeReceiver = false, location = null, fixed = null),
                    null,
                )
            try {
                withTimeout(DEADLINE_MS) {
                    var seq = 0UL
                    while (sink.lines.isEmpty()) {
                        seq = session.nextView(seq)?.seq ?: error("the capture ended unheard")
                    }
                }
            } finally {
                withTimeout(DEADLINE_MS) { session.stop() }
            }
            Unit
        }

    @Test
    fun `app scans on the simulator when driven by intents`() =
        runBlocking {
            // An app sets it before it starts the app core; the test process starts with none.
            Os.setenv("SQLITE_TMPDIR", context.cacheDir.absolutePath, true)
            val captures = File(context.filesDir, "captures-test").also { it.deleteRecursively() }
            val location = LocationFeed()
            val app = WartuiApp.start(appConfig(captures), null, Settings.unsaved(), location, null)
            try {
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
            } finally {
                withTimeout(DEADLINE_MS) { app.shutdown() }
            }
        }

    @Test
    fun `app refuses to start when no temporary directory is set`() =
        runBlocking {
            // An export and an upload go through temporary files, so the app core refuses to
            // start until the app names their directory.
            withoutTempDirs {
                val captures = File(context.filesDir, "captures-refused").also { it.deleteRecursively() }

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
