package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex

/**
 * Asks for the notification permission when a capture starts (Start, Start without a fix), after
 * location, and when UPDATE is confirmed, so the service's notification shows in the shade. One
 * per process. Nothing else asks for it: the service runs without it, and Android lists it in the
 * task manager.
 *
 * Android's dialog says nothing of why, so a message saying why comes first ([explaining]):
 * CONTINUE opens the dialog, NOT NOW asks nothing. The message lives here, not in a caller, so no
 * action that asks can skip it. The caller's own work goes on whatever the answer: each sends its
 * intent before calling [onAction].
 *
 * It asks only while the gate reads not asked, as [LocationPrompter] does: a dismissed dialog
 * shows the message again at the next action. After a refusal it says nothing more, since the
 * operator refused having read why. NOT NOW holds for the process: asking at every Start would
 * nag, and the next launch is a fresh session.
 *
 * The message takes no [SystemPrompts] turn. It is the app's own sheet, and [PermissionGate.request]
 * takes the turn for Android's dialog, which is not reentrant.
 */
class NotificationPrompter(
    private val gate: PermissionGate,
) {
    /** Held while the message or the system's dialog is up, so two quick actions show one of each. */
    private val asking = Mutex()

    private val shown = MutableStateFlow(false)

    /** Whether the message saying why is up, waiting for [proceed] or [notNow]. */
    val explaining: StateFlow<Boolean> = shown.asStateFlow()

    /**
     * The answer the message waits for, while it is up. Plain fields serve: the ViewModels that act
     * and the sheet that answers all run on the main thread.
     */
    private var answer: CompletableDeferred<Boolean>? = null

    /** The operator answered NOT NOW in this process. */
    private var heldOff = false

    suspend fun onAction() {
        if (!asking.tryLock()) return
        try {
            if (heldOff || gate.state.value.notifications != Grant.NotAsked) return
            if (explain()) gate.request(AppPermission.Notifications) else heldOff = true
        } finally {
            asking.unlock()
        }
    }

    /** CONTINUE: Android's dialog follows. */
    fun proceed() {
        answer?.complete(true)
    }

    /** NOT NOW, or the message swiped away: nothing is asked until the process starts again. */
    fun notNow() {
        answer?.complete(false)
    }

    /** Shows the message until it is answered; a cancelled caller takes it down with it. */
    private suspend fun explain(): Boolean {
        val pending = CompletableDeferred<Boolean>()
        answer = pending
        shown.value = true
        try {
            return pending.await()
        } finally {
            answer = null
            shown.value = false
        }
    }
}
