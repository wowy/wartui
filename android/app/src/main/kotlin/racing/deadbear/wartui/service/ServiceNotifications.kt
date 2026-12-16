package racing.deadbear.wartui.service

import android.Manifest
import android.app.Notification
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.MainActivity
import racing.deadbear.wartui.R

/**
 * The service's notification on Android: its channel, and the notification the service starts
 * with and [ServiceNotifier] updates, in a capture's form or an update's.
 *
 * It keeps the [latest] notice, so the service starts with what the notifier last posted or
 * primed. A post redraws the notification only while the service runs, checked on [main], where
 * the service starts and stops: a post that arrives after the service has gone cannot bring its
 * removed notification back.
 */
class ServiceNotifications(
    private val context: Context,
    private val main: CoroutineDispatcher,
) : NoticePoster {
    @Volatile
    private var latest: ServiceNotice? = null

    init {
        val channel =
            NotificationChannelCompat
                .Builder(CHANNEL_ID, NotificationManagerCompat.IMPORTANCE_LOW)
                .setName(context.getString(R.string.service_channel))
                .build()
        NotificationManagerCompat.from(context).createNotificationChannel(channel)
    }

    /** The notification for the latest notice, or a plain one before the first. */
    fun notification(): Notification {
        val notice = latest
        val builder =
            NotificationCompat
                .Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.bear_line)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setCategory(NotificationCompat.CATEGORY_SERVICE)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        when (notice) {
            is ServiceNotice.Capture -> {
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

            is ServiceNotice.Update -> {
                builder.setContentTitle(notice.title ?: context.getString(R.string.update_notice_title))
                notice.text?.let { builder.setContentText(it) }
            }

            null -> {
                // The controller primes each start, so only a stopped service's clear that lands
                // after the next start's prime gets here. The notifier's first post replaces it.
                builder.setContentTitle(context.getString(R.string.service_starting))
            }
        }
        if (notice != null) {
            builder.setContentIntent(activity(notice.tap))
            notice.stop?.let { stop -> builder.addAction(0, context.getString(R.string.capture_stop), activity(stop)) }
        }
        return builder.build()
    }

    /** Forget the latest notice, so the next service starts with the plain notification. */
    fun clear() {
        latest = null
    }

    override fun prime(notice: ServiceNotice) {
        latest = notice
    }

    override suspend fun post(notice: ServiceNotice) {
        latest = notice
        withContext(main) {
            // Without the grant, Android shows the service in the task manager only.
            val permitted =
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
                    PackageManager.PERMISSION_GRANTED
            if (CaptureService.running && permitted) {
                NotificationManagerCompat.from(context).notify(CaptureService.NOTIFICATION_ID, notification())
            }
        }
    }

    /** Opens the app with [tap]'s action, which the activity reads back as the same [NotificationTap]. */
    private fun activity(tap: NotificationTap): PendingIntent {
        val (action, request) =
            when (tap) {
                NotificationTap.Scan -> ACTION_OPEN_SCAN to REQUEST_OPEN_SCAN
                NotificationTap.Stop -> ACTION_CONFIRM_STOP to REQUEST_STOP
                NotificationTap.Device -> ACTION_OPEN_DEVICE to REQUEST_OPEN_DEVICE
            }
        val intent =
            Intent(context, MainActivity::class.java)
                .setAction(action)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return PendingIntent.getActivity(context, request, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private companion object {
        /**
         * `capture`, though the channel carries updates too. The ID is never shown, and a new one
         * would leave the old channel, with the operator's settings for it, orphaned in the
         * system's settings.
         */
        const val CHANNEL_ID = "capture"
        const val REQUEST_OPEN_SCAN = 1
        const val REQUEST_STOP = 2
        const val REQUEST_OPEN_DEVICE = 3
    }
}
