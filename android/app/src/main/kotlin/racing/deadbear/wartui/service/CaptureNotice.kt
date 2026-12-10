package racing.deadbear.wartui.service

import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import racing.deadbear.wartui.core.AppModel

/**
 * What the capture's notification shows, taken from the Scan tab's model: its headline as the
 * title, and the unique counts and the position as the text. The poster words the text from a
 * string resource.
 *
 * [uniqueBluetooth] is null when the capture scans Wi-Fi only, so the text leaves out a count
 * that stays at zero. [position] is the model's wording for the notification, not the Scan tab's
 * line.
 */
data class CaptureNotice(
    val title: String,
    val uniqueWifi: ULong,
    val uniqueBluetooth: ULong?,
    val position: String,
)

fun captureNotice(model: AppModel): CaptureNotice =
    CaptureNotice(
        title = model.scan.headline.text,
        uniqueWifi = model.scan.uniqueWifi,
        uniqueBluetooth = model.scan.uniqueBluetooth.takeIf { model.scan.scansBluetooth },
        position = model.scan.noticePosition,
    )

/** Shows a [CaptureNotice]: Android's notification, behind an interface so the throttle runs in a JVM test. */
interface NoticePoster {
    suspend fun post(notice: CaptureNotice)
}

/**
 * Follows the models into the capture's notification. A model arrives several times a second, and
 * a notification redrawn that often costs battery for nothing a glance can read, so it posts the
 * first at once, then at most one every five seconds, always the latest.
 */
class CaptureNotifier(
    private val models: StateFlow<AppModel>,
    private val poster: NoticePoster,
) {
    /** Posts until cancelled. */
    suspend fun run() {
        models
            .map(::captureNotice)
            .distinctUntilChanged()
            .conflate()
            .collect { notice ->
                poster.post(notice)
                delay(PERIOD_MS)
            }
    }

    private companion object {
        const val PERIOD_MS = 5_000L
    }
}
