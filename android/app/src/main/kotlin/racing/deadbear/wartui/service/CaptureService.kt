package racing.deadbear.wartui.service

import android.annotation.SuppressLint
import android.app.Notification
import android.app.Service
import android.content.Intent
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.ServiceCompat
import racing.deadbear.wartui.WartuiApplication
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.appcore.LogcatLog

/**
 * Keeps the process, and with it the app core's capture or update, alive with the screen off. It
 * holds no state of either: the app core lives in the process, and [CaptureServiceController]
 * starts and stops this service as the core's model says.
 *
 * Each start carries the types to run as, worked out from the grants and the link, and calls
 * `startForeground` again, which changes the types of a service already running. Refused them
 * all, it tries each type alone before it gives up. It holds a partial wake lock while it runs.
 *
 * It is not sticky. A process the system kills leaves a capture file complete up to its WAL, and
 * nothing resumes the capture or the update.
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
        // Once `startForegroundService` has been called, a service that never reaches the
        // foreground crashes the app, whether it stops itself or the system's timeout runs out.
        // So a refused set of types falls back to each type alone before giving up.
        val got = attempts(mask).firstOrNull { attempt -> foreground(attempt, notification) }
        if (got == null) {
            // Android gives no clean exit here: the stop below may still crash the app. The
            // starter hears of it, so the capture runs on in the foreground only.
            (application as WartuiApplication).serviceStarter.refuse()
            running = false
            release()
            stopSelf()
            return START_NOT_STICKY
        }
        running = true
        log.info("capture service started: types=${serviceTypesOf(got)}")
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
        // The next service starts with its own primed notice, not this one's.
        (application as WartuiApplication).notices.clear()
        release()
        log.info("capture service stopped")
        super.onDestroy()
    }

    /** The masks to try in turn: [mask] whole, then each type it holds alone, Bluetooth's first. */
    private fun attempts(mask: Int): List<Int> {
        val alone =
            listOf(ServiceType.ConnectedDevice, ServiceType.Location)
                .map { serviceTypeMask(setOf(it)) }
                .filter { it and mask != 0 && it != mask }
        return listOf(mask) + alone
    }

    /** Whether the service reached the foreground as [mask]. */
    private fun foreground(
        mask: Int,
        notification: Notification,
    ): Boolean =
        try {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, mask)
            true
        } catch (refused: SecurityException) {
            log.warn("capture service refused ${serviceTypesOf(mask)}: $refused")
            false
        } catch (refused: IllegalStateException) {
            // Android's refusals of a foreground start or of its types are among these.
            log.warn("capture service refused ${serviceTypesOf(mask)}: $refused")
            false
        }

    // Held for the whole capture or update, and a capture may run for hours, so no timeout fits. It
    // is released in onDestroy, and by the process's death.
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

        /** The service's notification. The emulator test reads it. */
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
