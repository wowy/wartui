package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.CompletableDeferred
import java.util.concurrent.ConcurrentHashMap

/**
 * Who waits for Android's USB dialog, by plug, and which answers are theirs.
 *
 * Plugs are numbered afresh in each process, so a dialog a killed process left up names a plug this
 * process may be asking about. Each process asks under an [identifier] of its own, which the
 * answer carries back, and an answer under another is dropped.
 *
 * An answer under none is taken. Every process asks under one, so it cannot be another's, and a
 * platform that dropped the identifier would otherwise lose every answer: a refusal would then hold
 * the prompt's turn until the device is unplugged.
 */
class PermissionAnswers(
    val identifier: String,
) {
    private val asking = ConcurrentHashMap<Int, CompletableDeferred<Boolean>>()

    /** Run [ask], which shows the dialog for [plug], and return the answer. */
    suspend fun await(
        plug: Int,
        ask: () -> Unit,
    ): Boolean {
        val answer = CompletableDeferred<Boolean>()
        asking[plug] = answer
        try {
            ask()
            return answer.await()
        } finally {
            asking.remove(plug, answer)
        }
    }

    /** Android answered [granted] for [plug], under [identifier], which may be another process's or none. */
    fun answer(
        identifier: String?,
        plug: Int,
        granted: Boolean,
    ) {
        if (identifier == null || identifier == this.identifier) asking[plug]?.complete(granted)
    }
}
