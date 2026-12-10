package racing.deadbear.wartui.service

import android.Manifest
import android.app.Notification
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.MainActivity
import racing.deadbear.wartui.R

/**
 * The capture's notification on Android: its channel, and the notification the service starts
 * with and [CaptureNotifier] updates.
 *
 * It keeps the [latest] notice, so the service starts with what the notifier last posted. A post
 * redraws the notification only while the service runs, checked on [main], where the service
 * starts and stops: a post that arrives after the service has gone cannot bring its removed
 * notification back.
 */
class CaptureNotifications(
    private val context: Context,
    private val main: CoroutineDispatcher,
) : NoticePoster {
    @Volatile
    private var latest: CaptureNotice? = null

    init {
        val channel =
            NotificationChannelCompat
                .Builder(CHANNEL_ID, NotificationManagerCompat.IMPORTANCE_LOW)
                .setName(context.getString(R.string.capture_channel))
                .build()
        NotificationManagerCompat.from(context).createNotificationChannel(channel)
    }

    /** The notification for the latest notice, or a plain one before the first. */
    fun notification(): Notification {
        val notice = latest
        val open = activity(ACTION_OPEN_SCAN, REQUEST_OPEN)
        val stop = activity(ACTION_CONFIRM_STOP, REQUEST_STOP)
        val builder =
            NotificationCompat
                .Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.bear_line)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setCategory(NotificationCompat.CATEGORY_SERVICE)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
                .setContentIntent(open)
                .addAction(0, context.getString(R.string.capture_stop), stop)
        if (notice == null) {
            builder.setContentTitle(context.getString(R.string.capture_starting))
        } else {
            val text =
                when (val bluetooth = notice.uniqueBluetooth) {
                    null -> {
                        context.getString(R.string.capture_text, notice.uniqueWifi.toLong(), notice.position)
                    }

                    else -> {
                        context.getString(
                            R.string.capture_text_bluetooth,
                            notice.uniqueWifi.toLong(),
                            bluetooth.toLong(),
                            notice.position,
                        )
                    }
                }
            builder
                .setContentTitle(notice.title)
                .setContentText(text)
        }
        return builder.build()
    }

    /** Forget the latest notice, so the next service starts with the plain notification. */
    fun clear() {
        latest = null
    }

    override suspend fun post(notice: CaptureNotice) {
        latest = notice
        withContext(main) {
            // Without the grant, Android 13 and later show the service in the task manager only.
            val permitted =
                Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                    ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
                    PackageManager.PERMISSION_GRANTED
            if (CaptureService.running && permitted) {
                NotificationManagerCompat.from(context).notify(CaptureService.NOTIFICATION_ID, notification())
            }
        }
    }

    /** Opens the app with [action], which the activity reads as a [NotificationTap]. */
    private fun activity(
        action: String,
        request: Int,
    ): PendingIntent {
        val intent =
            Intent(context, MainActivity::class.java)
                .setAction(action)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return PendingIntent.getActivity(context, request, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private companion object {
        const val CHANNEL_ID = "capture"
        const val REQUEST_OPEN = 1
        const val REQUEST_STOP = 2
    }
}
