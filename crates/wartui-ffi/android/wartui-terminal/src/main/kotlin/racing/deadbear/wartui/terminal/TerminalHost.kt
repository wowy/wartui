package racing.deadbear.wartui.terminal

import android.content.Context
import com.termux.terminal.TerminalSession
import com.termux.terminal.TerminalSessionClient
import java.io.File

/**
 * The sessions, kept for the life of the process rather than of an activity.
 *
 * Android destroys an activity on a rotation and whenever it wants the memory, and a capture
 * must not end with it. The next activity finds its session here and attaches its view to it.
 */
object TerminalHost {
    /** How many lines of scrollback a session keeps. */
    private const val TRANSCRIPT_ROWS = 2000

    private val sessions = HashMap<String, TerminalSession>()

    /**
     * The session for [command], or the shell's for none: the one running, else a new one.
     * Called on the main thread, which the session answers its client on.
     */
    fun session(context: Context, command: List<String>?, client: TerminalSessionClient): TerminalSession {
        val key = key(command)
        sessions[key]?.let { held ->
            held.updateTerminalSessionClient(client)
            return held
        }
        val places = places(context)
        Environment.directories(places).forEach { File(it).mkdirs() }
        File(Environment.rcFile(places)).writeText(Environment.RC)
        val launch = Environment.launch(places, System.getenv(), command)
        val session = TerminalSession(
            launch.program,
            launch.cwd,
            launch.args.toTypedArray(),
            launch.env.toTypedArray(),
            TRANSCRIPT_ROWS,
            client,
        )
        sessions[key] = session
        return session
    }

    /** End [command]'s session, or the shell's, and forget it. */
    fun end(command: List<String>?) {
        sessions.remove(key(command))?.finishIfRunning()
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

    // No argument holds a NUL, so no two commands share a key, and none is the shell's.
    private fun key(command: List<String>?): String = command?.joinToString("\u0000", prefix = "\u0000") ?: ""
}
