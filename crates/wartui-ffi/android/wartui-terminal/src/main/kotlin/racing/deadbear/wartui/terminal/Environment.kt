package racing.deadbear.wartui.terminal

/** The app's directories a session is built from. */
data class Places(
    /** Where Android extracts the app's native libraries, the one place it runs a program from. */
    val nativeLibraryDir: String,
    val filesDir: String,
    val cacheDir: String,
    /** The app's directory on shared storage, which `adb pull` reaches. */
    val externalFilesDir: String,
)

/** What a session starts. */
data class Launch(
    val program: String,
    /** The whole `argv`, its name first: the widget passes it to `execvp` as it is. */
    val args: List<String>,
    /** `NAME=value` each. The widget clears the child's environment and sets only these. */
    val env: List<String>,
    val cwd: String,
)

/**
 * What the terminal runs, and the environment it runs in.
 *
 * The binary ships as a native library, because Android runs nothing from storage an app can
 * write. An operator types commands, so the session is the system shell with `wartui` defined as
 * a function over the binary's path. A given command runs the binary itself, with no shell.
 */
object Environment {
    /** The binary's name under [Places.nativeLibraryDir]. */
    const val BINARY = "libwartui.so"
    const val SHELL = "/system/bin/sh"

    /** The file the shell reads at start, named in `ENV`. */
    fun rcFile(places: Places): String = "${places.filesDir}/shrc"

    /** The shell's start-up file: `wartui` as a command, and a prompt. */
    const val RC = "wartui() { \"\$WARTUI_BIN\" \"\$@\"; }\nPS1='\$ '\n"

    /** Where `wartui.toml` is kept, under `.config`. */
    fun home(places: Places): String = "${places.filesDir}/home"

    fun tmp(places: Places): String = "${places.cacheDir}/tmp"

    /**
     * The socket the binary connects back to, for what only an app is given: the bridge's USB
     * device and the phone's Bluetooth.
     */
    fun socket(places: Places): String = "${places.filesDir}/app.sock"

    /** Every directory a launch names, for the caller to create. */
    fun directories(places: Places): List<String> = listOf(home(places), tmp(places), places.externalFilesDir)

    /**
     * The shell, or [command] run by the binary directly when one is given. [inherited] is the
     * app's own environment, of which the child keeps `PATH` and the directories Android names.
     */
    fun launch(
        places: Places,
        inherited: Map<String, String>,
        command: List<String>?,
    ): Launch {
        val binary = "${places.nativeLibraryDir}/$BINARY"
        val env =
            buildList {
                add("HOME=${home(places)}")
                // SQLite and every temporary file the binary writes go here.
                add("TMPDIR=${tmp(places)}")
                add("PATH=${inherited["PATH"] ?: "/system/bin"}")
                add("TERM=xterm-256color")
                add("COLORTERM=truecolor")
                add("WARTUI_BIN=$binary")
                add("ENV=${rcFile(places)}")
                add("WARTUI_APP_SOCKET=${socket(places)}")
                // The time zone data and the shell's tools find the system through these. The
                // `ANDROID_SOCKET_` ones number descriptors of the app's, which the child does not hold.
                inherited
                    .filterKeys { it.startsWith("ANDROID_") && !it.startsWith("ANDROID_SOCKET_") }
                    .toSortedMap()
                    .forEach { (name, value) -> add("$name=$value") }
            }
        // A capture's default name is relative, so it lands in the working directory.
        return if (command == null) {
            Launch(SHELL, listOf("sh"), env, places.externalFilesDir)
        } else {
            Launch(binary, listOf("wartui") + command, env, places.externalFilesDir)
        }
    }
}
