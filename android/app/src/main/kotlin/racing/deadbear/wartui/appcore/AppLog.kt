package racing.deadbear.wartui.appcore

import android.util.Log

/** The app's own log lines, behind an interface so the classes that write them run in a JVM test. */
interface AppLog {
    fun info(message: String)

    fun warn(message: String)
}

/** [AppLog] to Logcat, under [tag], so a reader can filter one part of the app. */
class LogcatLog(
    private val tag: String = TAG,
) : AppLog {
    override fun info(message: String) {
        Log.i(tag, message)
    }

    override fun warn(message: String) {
        Log.w(tag, message)
    }

    private companion object {
        const val TAG = "wartui"
    }
}
