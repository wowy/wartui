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
 * Android's dialog says nothing of why, so a message saying why comes first ([explaining]). The
 * message lives here, not in a caller, so no action that asks can skip it. The caller's own work
 * goes on whatever the answer: each sends its intent before calling [onAction].
 *
 * - CONTINUE ([proceed]) opens Android's dialog.
 * - NO THANKS ([noThanks]) asks nothing, and the message stays down until Settings shows skipped
 *   messages again ([skipped]). The operator chose, so the answer is kept on the phone.
 * - A swipe, back or a tap outside ([dismissed]) answers nothing: the message shows again at the
 *   next action, since a stray swipe must not silence it for good.
 *
 * It asks only while the gate reads not asked, as [LocationPrompter] does: a dismissed dialog
 * shows the message again at the next action. After a refusal it says nothing more, since the
 * operator refused having read why.
 *
 * The message takes no [SystemPrompts] turn. It is the app's own sheet, and [PermissionGate.request]
 * takes the turn for Android's dialog, which is not reentrant.
 */
class NotificationPrompter(
    private val gate: PermissionGate,
    private val skipped: SkippedMessages,
) {
    /** Held while the message or the system's dialog is up, so two quick actions show one of each. */
    private val asking = Mutex()

    private val shown = MutableStateFlow(false)

    /** Whether the message saying why is up, waiting for its answer. */
    val explaining: StateFlow<Boolean> = shown.asStateFlow()

    /**
     * The answer the message waits for, while it is up. Plain fields serve: the ViewModels that act
     * and the sheet that answers all run on the main thread.
     */
    private var answer: CompletableDeferred<Answer>? = null

    suspend fun onAction() {
        if (!asking.tryLock()) return
        try {
            if (AppPermission.Notifications in skipped.skipped.value) return
            if (gate.state.value.notifications != Grant.NotAsked) return
            when (explain()) {
                Answer.Continue -> gate.request(AppPermission.Notifications)
                Answer.NoThanks -> skipped.skip(AppPermission.Notifications)
                Answer.Dismissed -> Unit
            }
        } finally {
            asking.unlock()
        }
    }

    /** CONTINUE: Android's dialog follows. */
    fun proceed() {
        answer?.complete(Answer.Continue)
    }

    /** NO THANKS: the message stays down until Settings shows it again. */
    fun noThanks() {
        answer?.complete(Answer.NoThanks)
    }

    /** The message swiped away, closed with back or tapped outside: it answers nothing. */
    fun dismissed() {
        answer?.complete(Answer.Dismissed)
    }

    /** Shows the message until it is answered; a cancelled caller takes it down with it. */
    private suspend fun explain(): Answer {
        val pending = CompletableDeferred<Answer>()
        answer = pending
        shown.value = true
        try {
            return pending.await()
        } finally {
            answer = null
            shown.value = false
        }
    }

    private enum class Answer { Continue, NoThanks, Dismissed }
}
