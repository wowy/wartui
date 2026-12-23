package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.sync.Mutex

/**
 * Asks for [permission] once an operator's action needs it, after a message saying why
 * ([explaining]), since Android's dialog says nothing of why. The message lives here, not in a
 * caller, so no action that asks can skip it. The caller's own work goes on whatever the answer:
 * one that needs the grant, as a Bluetooth connect does, waits for [onAction] to return, and any
 * other sends its intent or opens its tab first. A caller that needs the grant never runs beside
 * another one asking, since [onAction] returns at once while another holds it: the Device tab keeps
 * one Bluetooth choice at a time, and a new one waits for the last to finish.
 *
 * - CONTINUE ([proceed]) opens Android's dialog.
 * - NO THANKS ([noThanks]) asks nothing, and the message stays down until Settings shows skipped
 *   messages again ([skipped]). The operator chose, so the answer is kept on the phone.
 * - A swipe, back or a tap outside ([dismissed]) answers nothing: the message shows again at the
 *   next action, since a stray swipe must not silence it for good.
 *
 * It asks only while the gate reads not asked: a dismissed dialog answers nothing, so the message
 * shows again at the next action. After a refusal it says nothing more, since the operator refused
 * having read why.
 *
 * The message takes no [SystemPrompts] turn. It is the app's own sheet, and [PermissionGate.request]
 * takes the turn for Android's dialog, which is not reentrant.
 */
sealed class PermissionPrompter(
    private val permission: AppPermission,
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

    /** [wouldAsk] now, and each change of it while collected. */
    val asks: Flow<Boolean>
        get() = combine(gate.state, skipped.skipped) { _, _ -> wouldAsk() }

    /** Whether the next action's [onAction] would show the message: not skipped, and never asked. */
    fun wouldAsk(): Boolean = permission !in skipped.skipped.value && gate.state.value.of(permission) == Grant.NotAsked

    suspend fun onAction() {
        if (!asking.tryLock()) return
        try {
            if (!wouldAsk()) return
            when (explain()) {
                Answer.Continue -> gate.request(permission)
                Answer.NoThanks -> skipped.skip(permission)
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
