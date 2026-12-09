package racing.deadbear.wartui.service

import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import racing.deadbear.wartui.core.AppModel

/**
 * What the capture's notification shows, taken from the Scan tab's model: its headline as the
 * title, and the unique AP count and the position line as the text. The poster words the text
 * from a string resource.
 */
data class CaptureNotice(
    val title: String,
    val uniqueWifi: ULong,
    val position: String,
)

fun captureNotice(model: AppModel): CaptureNotice =
    CaptureNotice(
        title = model.scan.headline.text,
        uniqueWifi = model.scan.uniqueWifi,
        position = model.scan.position.text,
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
