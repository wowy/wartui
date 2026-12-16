package racing.deadbear.wartui.service

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.platform.prefs.PhonePrefs

/** The phone's vibration, behind an interface so the buzzer runs in a JVM test. */
interface Buzz {
    /** The link to the device dropped. */
    fun drop()

    /** The link came back. */
    fun back()
}

/**
 * Buzzes when the link to the device drops during a capture, and differently when it returns, as
 * the Pager does: a driver not looking at the phone would otherwise miss a dead capture.
 *
 * It buzzes on the edge only, never again while the link stays down, and never outside a capture:
 * the app core keeps the stage through a drop and a return, so the stage says a capture runs. The
 * first model of a capture sets where the link stands without a buzz. It reads the operator's
 * preference at each edge, and stays quiet while the saved preferences are unread.
 */
class LinkBuzzer(
    models: StateFlow<AppModel>,
    private val prefs: PhonePrefs,
    private val buzz: Buzz,
    scope: CoroutineScope,
) {
    /** The buzzer's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            var up: Boolean? = null
            models.collect { model ->
                when (model.stage) {
                    Stage.WAITING_FOR_FIX, Stage.SCANNING -> {
                        val was = up
                        val now = model.link.up
                        if (was != null && was != now && prefs.state.value?.vibrateOnLinkDrop == true) {
                            if (now) buzz.back() else buzz.drop()
                        }
                        up = now
                    }

                    Stage.NO_BRIDGE, Stage.CONNECTING, Stage.IDLE, Stage.STOPPING, Stage.SUMMARY, Stage.UPDATING -> {
                        up = null
                    }
                }
            }
        }
}
