package racing.deadbear.wartui.terminal

import android.content.Intent
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assertions.fail
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.gatt.AndroidStack
import java.io.File

/** The longest any wait takes, on an emulator that shares its host. */
const val DEADLINE_MS = 60_000L

/** The packaged binary on the terminal widget, on a device: what no JVM test reaches. */
class TerminalTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val places = TerminalHost.places(context)
    private var started: TerminalActivity? = null
    private var command: List<String>? = null

    /** Granted here, so the app's request for Bluetooth opens no dialog over the terminal. */
    @BeforeEach
    fun allowBluetooth() {
        AndroidStack.PERMISSIONS.forEach {
            instrumentation.uiAutomation.grantRuntimePermission(context.packageName, it)
        }
    }

    @AfterEach
    fun close() {
        instrumentation.runOnMainSync {
            TerminalHost.end(command)
            started?.finish()
        }
        captures().forEach { it.delete() }
    }

    /** Every file a capture leaves in the working directory. */
    private fun captures(): List<File> =
        File(places.externalFilesDir).listFiles { file -> file.name.startsWith("wartui-") }?.toList().orEmpty()

    /** The shell's terminal, or one running `wartui` with [arguments]. */
    private fun start(arguments: List<String>?): TerminalActivity {
        command = arguments
        val intent =
            if (arguments == null) {
                Intent(context, TerminalActivity::class.java)
            } else {
                Intent(context, CommandActivity::class.java)
                    .putExtra(CommandActivity.COMMAND, arguments.toTypedArray())
            }
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return (instrumentation.startActivitySync(intent) as TerminalActivity).also { started = it }
    }

    /** Everything the terminal has drawn. The emulator belongs to the main thread. */
    private fun screen(activity: TerminalActivity): String {
        var text = ""
        instrumentation.runOnMainSync {
            text =
                activity.session.emulator
                    ?.screen
                    ?.transcriptText
                    .orEmpty()
        }
        return text
    }

    private fun type(
        activity: TerminalActivity,
        text: String,
    ) {
        val bytes = text.toByteArray()
        instrumentation.runOnMainSync { activity.session.write(bytes, 0, bytes.size) }
    }

    /** Wait until [done] holds for the screen, and fail with the screen when it never does. */
    private fun until(
        activity: TerminalActivity,
        what: String,
        done: (String) -> Boolean,
    ): String {
        val deadline = System.currentTimeMillis() + DEADLINE_MS
        var text = screen(activity)
        while (!done(text)) {
            if (System.currentTimeMillis() > deadline) fail<Unit>("the terminal never showed $what:\n$text")
            Thread.sleep(200)
            text = screen(activity)
        }
        return text
    }

    @Test
    fun terminal_draws_the_fleet_when_wartui_runs_the_simulator() {
        val db = File(context.cacheDir, "sim.db")
        listOf("", "-wal", "-shm").forEach { File(db.path + it).delete() }
        val activity = start(listOf("--sim", "3", "--lat", "37.7749", "--lon", "-122.4194", "--db", db.path))

        // The simulator's three nodes, by the slot labels the fleet table gives them.
        until(activity, "the simulated fleet") { "N1" in it && "N2" in it && "N3" in it }

        type(activity, "q")
        until(activity, "the process ending") { "Process completed" in it }
    }

    @Test
    fun terminal_runs_wartui_from_the_shell_when_command_is_typed() {
        val activity = start(null)
        until(activity, "the shell's prompt") { it.trimEnd().endsWith("$") }

        // The shell's function over the binary's path: the rc file was read, and Android let a
        // shell of the app's run a program from the native library directory.
        type(activity, "wartui --version\n")

        until(activity, "wartui's version") { Regex("""wartui \d+\.\d+\.\d+""").containsMatchIn(it) }
    }

    @Test
    fun terminal_reports_no_ch343_when_ports_are_listed_on_an_emulator() {
        val activity = start(listOf("ports"))

        // The binary asked the app over its socket, and the app answered that nothing is
        // attached. With no socket it says instead that a terminal has no serial ports.
        until(activity, "the listing of no board") { "No Espressif board or CH343 is attached" in it }
    }

    @Test
    fun terminal_asks_the_phones_bluetooth_when_bluetooth_link_is_asked() {
        val activity = start(listOf("status", "--link", "bluetooth"))

        // No bridge is near an emulator, so the command fails, in words only the phone's own
        // Bluetooth gives: the binary asked the app over its socket, and Android answered. An
        // emulator's Bluetooth is on, off or absent by its image. With no socket the binary says
        // instead that only the terminal app reaches Bluetooth.
        val answers =
            listOf(
                "no bridge advertised over Bluetooth",
                "Bluetooth is off on this phone",
                "this phone has no Bluetooth",
            )
        until(activity, "Android's answer about Bluetooth") { screen -> answers.any { it in flat(screen) } }
    }

    /** [screen] with its line breaks out, since the terminal wraps a long line anywhere. */
    private fun flat(screen: String) = screen.replace("\n", "")

    @Test
    fun terminal_writes_capture_to_external_files_when_simulator_runs() {
        captures().forEach { it.delete() }
        val activity = start(listOf("--sim", "1", "--lat", "37.7749", "--lon", "-122.4194"))

        until(activity, "the simulated fleet") { "N1" in it }

        // The default capture is named for the date, in the working directory.
        assertTrue(captures().any { it.name.endsWith(".db") }, "no capture under ${places.externalFilesDir}")
        type(activity, "q")
        until(activity, "the process ending") { "Process completed" in it }
    }
}
