package racing.deadbear.wartui.service

import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Stage

/**
 * What the service's notification shows: a capture's or an update's. The service keeps either
 * alive with the screen off, and each opens its own tab and offers its own actions.
 */
sealed interface ServiceNotice {
    /**
     * A capture's, taken from the Scan tab's model: its headline as the title, and the unique
     * counts and the position as the text. The poster words the text from a string resource.
     *
     * [uniqueBluetooth] is null when the capture scans Wi-Fi only, so the text leaves out a count
     * that stays at zero. [position] is the model's wording for the notification, not the Scan
     * tab's line.
     */
    data class Capture(
        val title: String,
        val uniqueWifi: ULong,
        val uniqueBluetooth: ULong?,
        val position: String,
    ) : ServiceNotice

    /**
     * An update's: the core's step as the title and its notification line as the text, both as
     * the core words them. Either is null when the core gives none, and the poster falls back on
     * a title of its own.
     */
    data class Update(
        val title: String?,
        val text: String?,
    ) : ServiceNotice
}

/** The notice for [model]: an update's while one runs, else the capture's. */
fun serviceNotice(model: AppModel): ServiceNotice =
    when (model.stage) {
        Stage.UPDATING -> {
            val running = model.device.update.running
            ServiceNotice.Update(title = running?.step?.text, text = running?.noticeLine)
        }

        Stage.NO_BRIDGE,
        Stage.CONNECTING,
        Stage.IDLE,
        Stage.WAITING_FOR_FIX,
        Stage.SCANNING,
        Stage.STOPPING,
        Stage.SUMMARY,
        -> {
            ServiceNotice.Capture(
                title = model.scan.headline.text,
                uniqueWifi = model.scan.uniqueWifi,
                uniqueBluetooth = model.scan.uniqueBluetooth.takeIf { model.scan.scansBluetooth },
                position = model.scan.noticePosition,
            )
        }
    }

/** What a tap on the notification opens: the tab of whatever the service keeps alive. */
val ServiceNotice.tap: NotificationTap
    get() =
        when (this) {
            is ServiceNotice.Capture -> NotificationTap.Scan
            is ServiceNotice.Update -> NotificationTap.Device
        }

/** The notification's STOP, or null for none. An update has none: its STOP is the Device tab's, beside the step it would cut short. */
val ServiceNotice.stop: NotificationTap?
    get() =
        when (this) {
            is ServiceNotice.Capture -> NotificationTap.Stop
            is ServiceNotice.Update -> null
        }

/** Shows a [ServiceNotice]: Android's notification, behind an interface so the throttle runs in a JVM test. */
interface NoticePoster {
    suspend fun post(notice: ServiceNotice)

    /**
     * Keep [notice] for the service's first notification without posting it, so a service started
     * next starts in the right form.
     */
    fun prime(notice: ServiceNotice)
}

/**
 * Follows the models into the service's notification. A model arrives several times a second, and
 * a notification redrawn that often costs battery for nothing a glance can read, so it posts the
 * first at once, then at most one every five seconds, always the latest.
 */
class ServiceNotifier(
    private val models: StateFlow<AppModel>,
    private val poster: NoticePoster,
) {
    /** Posts until cancelled. */
    suspend fun run() {
        models
            .map(::serviceNotice)
            .distinctUntilChanged()
            .conflate()
            .collect { notice ->
                poster.post(notice)
                delay(PERIOD_MS)
            }
    }

    /** Hands the current model's notice to the poster ahead of a start, so the service never starts in the wrong form. */
    fun prime() = poster.prime(serviceNotice(models.value))

    private companion object {
        const val PERIOD_MS = 5_000L
    }
}
