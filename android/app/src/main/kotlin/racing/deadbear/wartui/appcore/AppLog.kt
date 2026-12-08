package racing.deadbear.wartui.appcore

import android.util.Log

/** The app's own log lines, behind an interface so the classes that write them run in a JVM test. */
interface AppLog {
    fun warn(message: String)
}

/** [AppLog] to Logcat. */
class LogcatLog : AppLog {
    override fun warn(message: String) {
        Log.w(TAG, message)
    }

    private companion object {
        const val TAG = "wartui"
    }
}
