package racing.deadbear.wartui.service

import android.annotation.SuppressLint
import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.ServiceCompat
import racing.deadbear.wartui.WartuiApplication
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.appcore.LogcatLog

/**
 * Keeps the process, and with it the app core's capture, alive with the screen off. It holds no
 * capture state: the app core lives in the process, and [CaptureServiceController] starts and
 * stops this service as the core's model says.
 *
 * Each start carries the types to run as, worked out from the grants held then, and calls
 * `startForeground` again, which changes the types of a service already running. It holds a
 * partial wake lock while it runs.
 *
 * It is not sticky. A process the system kills leaves a capture file complete up to its WAL, and
 * nothing resumes the capture.
 */
class CaptureService : Service() {
    private val log: AppLog = LogcatLog()

    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(
        intent: Intent?,
        flags: Int,
        startId: Int,
    ): Int {
        val mask = intent?.getIntExtra(EXTRA_TYPES, 0) ?: 0
        val notification = (application as WartuiApplication).notices.notification()
        try {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, mask)
        } catch (refused: SecurityException) {
            refuse(refused)
            return START_NOT_STICKY
        } catch (refused: IllegalStateException) {
            // Android's refusals of a foreground start or of its types are among these.
            refuse(refused)
            return START_NOT_STICKY
        }
        running = true
        log.info("capture service started: types=${serviceTypesOf(mask)}")
        hold()
        if (!wanted) {
            // Its stop came before it was in the foreground, and left the stop to it. Only this
            // start's id, so a newer start that arrived in between keeps it running.
            log.info("capture service stopped before it started")
            stopSelf(startId)
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = false
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        release()
        log.info("capture service stopped")
        super.onDestroy()
    }

    private fun refuse(refused: Exception) {
        log.warn("capture service refused: $refused")
        running = false
        release()
        stopSelf()
    }

    // Held for the whole capture, which may run for hours, so no timeout fits. It is released in
    // onDestroy, and by the process's death.
    @SuppressLint("WakelockTimeout")
    private fun hold() {
        if (wakeLock != null) return
        val lock = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKE_LOCK_TAG)
        lock.acquire()
        wakeLock = lock
        log.info("wake lock held")
    }

    private fun release() {
        val lock = wakeLock ?: return
        if (lock.isHeld) lock.release()
        wakeLock = null
        log.info("wake lock released")
    }

    companion object {
        /** The types to run as, a `ServiceInfo` mask. */
        internal const val EXTRA_TYPES = "racing.deadbear.wartui.extra.SERVICE_TYPES"

        /** The capture's notification. The emulator test reads it. */
        internal const val NOTIFICATION_ID = 1

        private const val WAKE_LOCK_TAG = "wartui:capture"

        /*
         * A service started with `startForegroundService` and stopped before it calls
         * `startForeground` crashes the app. So a stop and a start meet through two flags. The
         * starter clears [wanted], then stops the service only if it is [running]; the service sets
         * [running], then stops itself if no longer [wanted]. Either the starter sees it running
         * or the service sees it unwanted, and both stopping it is harmless.
         */

        /** Whether the starter wants the service running, set before each start and stop. */
        @Volatile
        internal var wanted = false

        /**
         * Whether the service is in the foreground, set on the main thread. The notifier redraws
         * the notification only while it is, and the starter stops only a service that is.
         */
        @Volatile
        internal var running = false
            private set
    }
}
