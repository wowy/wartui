package racing.deadbear.wartui.terminal

import android.content.Context
import android.util.Log
import com.termux.terminal.TerminalEmulator
import com.termux.terminal.TerminalSession
import com.termux.terminal.TerminalSessionClient
import racing.deadbear.wartui.gatt.AndroidStack
import racing.deadbear.wartui.gatt.GattDriver
import racing.deadbear.wartui.gatt.ThreadSerial
import racing.deadbear.wartui.socket.AndroidUsb
import racing.deadbear.wartui.socket.AppSocket
import racing.deadbear.wartui.socket.ServedRadio
import java.io.File
import java.io.IOException

/**
 * The sessions, kept for the life of the process rather than of an activity.
 *
 * Android destroys an activity on a rotation and whenever it wants the memory, and a capture
 * must not end with it. The next activity finds its session here and attaches its view to it.
 */
object TerminalHost {
    /** How many lines of scrollback a session keeps. */
    private const val TRANSCRIPT_ROWS = 2000

    /** By command, with the shell's under no command. */
    private val sessions = HashMap<List<String>?, TerminalSession>()

    /** The client each session answers to: its activity's, until that activity is gone. */
    private val clients = HashMap<List<String>?, TerminalSessionClient>()

    /** The text size the operator pinched each session's terminal to, kept as the session is. */
    private val textSizes = HashMap<List<String>?, Int>()

    /** The socket every session's binary connects back to, opened with the first session. */
    private var socket: AppSocket? = null

    /** The phone's USB, made with the first activity, which may hold its dialog back. */
    private var usb: AndroidUsb? = null

    private fun usb(context: Context): AndroidUsb = usb ?: AndroidUsb(context.applicationContext).also { usb = it }

    /**
     * Keep the USB permission dialog back while a dialog of the activity's is up, and let it
     * through after. Called on the main thread.
     */
    fun holdUsbDialog(context: Context) = usb(context).gate.hold()

    fun releaseUsbDialog(context: Context) = usb(context).gate.release()

    /**
     * The session for [command], or the shell's for none: the one running, else a new one.
     * Called on the main thread, which the session answers its client on.
     */
    fun session(
        context: Context,
        command: List<String>?,
        client: TerminalSessionClient,
    ): TerminalSession {
        clients[command] = client
        sessions[command]?.let { held ->
            held.updateTerminalSessionClient(client)
            return held
        }
        val places = places(context)
        Environment.directories(places).forEach { File(it).mkdirs() }
        File(Environment.rcFile(places)).writeText(Environment.RC)
        serve(context.applicationContext, places)
        val launch = Environment.launch(places, System.getenv(), command)
        val session =
            TerminalSession(
                launch.program,
                launch.cwd,
                launch.args.toTypedArray(),
                launch.env.toTypedArray(),
                TRANSCRIPT_ROWS,
                client,
            )
        sessions[command] = session
        return session
    }

    /**
     * [client]'s activity is gone. A session still answering to it is left answering to no one,
     * so it does not keep the activity and its view alive and draw to them. A later activity may
     * have attached already, and its client stays.
     */
    fun detach(
        command: List<String>?,
        client: TerminalSessionClient,
    ) {
        if (clients[command] !== client) return
        clients.remove(command)
        sessions[command]?.updateTerminalSessionClient(Detached)
    }

    /** The size the operator pinched [command]'s terminal to, when they did. */
    fun textSize(command: List<String>?): Int? = textSizes[command]

    fun keepTextSize(
        command: List<String>?,
        px: Int,
    ) {
        textSizes[command] = px
    }

    /** End [command]'s session, or the shell's, and forget it. */
    fun end(command: List<String>?) {
        textSizes.remove(command)
        clients.remove(command)
        sessions.remove(command)?.finishIfRunning()
    }

    /** Listen on the app's socket, once. A binary that cannot connect says so itself. */
    private fun serve(
        application: Context,
        places: Places,
    ) {
        if (socket != null) return
        val usb = usb(application)
        // One Bluetooth stack and one thread for the app. Each run of the binary gets a driver
        // of its own, which ends with its connection.
        val stack = AndroidStack(application)
        val serial = ThreadSerial("wartui-gatt")
        val listening =
            AppSocket(Environment.socket(places), usb.gate) { uuids, sink ->
                val driver = GattDriver(stack, serial, uuids)
                driver.attach(sink)
                ServedRadio(driver, driver::shutdown)
            }
        try {
            listening.start()
        } catch (e: IOException) {
            Log.e(TAG, "the app's socket did not open", e)
            return
        }
        usb.start()
        socket = listening
    }

    fun places(context: Context): Places {
        // Shared storage can be absent, on a phone mid-boot or with it ejected.
        val external = context.getExternalFilesDir(null) ?: File(context.filesDir, "captures")
        return Places(
            nativeLibraryDir = context.applicationInfo.nativeLibraryDir,
            filesDir = context.filesDir.path,
            cacheDir = context.cacheDir.path,
            externalFilesDir = external.path,
        )
    }

    private const val TAG = "wartui-terminal"

    /** What a session with no activity answers to. Its screen is drawn when one attaches. */
    private object Detached : TerminalSessionClient {
        override fun onTextChanged(changed: TerminalSession) {}

        override fun onTitleChanged(changed: TerminalSession) {}

        override fun onSessionFinished(finished: TerminalSession) {}

        override fun onCopyTextToClipboard(
            from: TerminalSession,
            text: String,
        ) {}

        override fun onPasteTextFromClipboard(into: TerminalSession) {}

        override fun onBell(from: TerminalSession) {}

        override fun onColorsChanged(changed: TerminalSession) {}

        override fun onTerminalCursorStateChange(visible: Boolean) {}

        override fun getTerminalCursorStyle(): Int = TerminalEmulator.DEFAULT_TERMINAL_CURSOR_STYLE

        override fun logError(
            tag: String,
            message: String,
        ) {
            Log.e(tag, message)
        }

        override fun logWarn(
            tag: String,
            message: String,
        ) {
            Log.w(tag, message)
        }

        override fun logInfo(
            tag: String,
            message: String,
        ) {
            Log.i(tag, message)
        }

        override fun logDebug(
            tag: String,
            message: String,
        ) {
            Log.d(tag, message)
        }

        override fun logVerbose(
            tag: String,
            message: String,
        ) {
            Log.v(tag, message)
        }

        override fun logStackTraceWithMessage(
            tag: String,
            message: String,
            e: Exception,
        ) {
            Log.e(tag, message, e)
        }

        override fun logStackTrace(
            tag: String,
            e: Exception,
        ) {
            Log.e(tag, "", e)
        }
    }
}
