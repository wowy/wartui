package racing.deadbear.wartui.appcore

import android.util.Log
import racing.deadbear.wartui.core.LogLevel
import racing.deadbear.wartui.core.LogSink

/** The library's log lines, to Logcat, each tagged with the Rust module it came from. */
class LogcatSink : LogSink {
    override fun log(
        level: LogLevel,
        target: String,
        message: String,
    ) {
        Log.println(level.priority(), target, message)
    }

    private fun LogLevel.priority(): Int =
        when (this) {
            LogLevel.ERROR -> Log.ERROR
            LogLevel.WARN -> Log.WARN
            LogLevel.INFO -> Log.INFO
            LogLevel.DEBUG -> Log.DEBUG
            LogLevel.TRACE -> Log.VERBOSE
        }
}
