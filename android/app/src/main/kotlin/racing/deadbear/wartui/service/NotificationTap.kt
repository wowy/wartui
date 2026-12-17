package racing.deadbear.wartui.service

/**
 * What the operator tapped in the service's notification. A capture's opens the Scan tab and
 * offers Stop; an update's opens the Device tab and offers no action. None stops anything: Stop
 * opens the Scan tab's own confirmation, since a stop is confirmed in the app.
 */
enum class NotificationTap { Scan, Stop, Device }

/** The tap an activity's intent [action] carries, or null for any other start. */
fun notificationTap(action: String?): NotificationTap? =
    when (action) {
        ACTION_OPEN_SCAN -> NotificationTap.Scan
        ACTION_CONFIRM_STOP -> NotificationTap.Stop
        ACTION_OPEN_DEVICE -> NotificationTap.Device
        else -> null
    }

const val ACTION_OPEN_SCAN = "racing.deadbear.wartui.action.OPEN_SCAN"
const val ACTION_CONFIRM_STOP = "racing.deadbear.wartui.action.CONFIRM_STOP"
const val ACTION_OPEN_DEVICE = "racing.deadbear.wartui.action.OPEN_DEVICE"
