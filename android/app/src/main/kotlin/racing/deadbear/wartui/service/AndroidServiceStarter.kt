package racing.deadbear.wartui.service

import android.content.Context
import android.content.Intent
import androidx.core.content.ContextCompat
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import racing.deadbear.wartui.appcore.AppLog

/**
 * [ServiceStarter] on Android: [CaptureService], with the types it runs as in its intent. One per
 * process, so the service reports a refusal of every type through [refuse].
 */
class AndroidServiceStarter(
    private val context: Context,
    private val log: AppLog,
) : ServiceStarter {
    private val refusals = MutableStateFlow(false)

    override val refused: StateFlow<Boolean> = refusals

    override fun start(types: Set<ServiceType>) {
        refusals.value = false
        val intent = Intent(context, CaptureService::class.java).putExtra(CaptureService.EXTRA_TYPES, serviceTypeMask(types))
        CaptureService.wanted = true
        try {
            ContextCompat.startForegroundService(context, intent)
        } catch (refused: IllegalStateException) {
            // `ForegroundServiceStartNotAllowedException` is one: Android refuses a start from
            // the background. The scan runs on, while the app is in the foreground.
            log.warn("foreground start refused: $refused")
            refusals.value = true
        }
    }

    /** The service reached the foreground as none of its types. */
    fun refuse() {
        refusals.value = true
    }

    /**
     * A service not yet in the foreground is left to stop itself once it is, since stopping it
     * before then crashes the app (`CaptureService`'s companion).
     */
    override fun stop() {
        CaptureService.wanted = false
        if (CaptureService.running) context.stopService(Intent(context, CaptureService::class.java))
    }
}
