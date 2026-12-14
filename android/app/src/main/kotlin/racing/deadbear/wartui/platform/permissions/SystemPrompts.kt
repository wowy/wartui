package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * One system prompt at a time, for the whole app: the permission requests, the enable-Bluetooth
 * prompt and Android's USB dialog each show inside [alone]. One per process.
 *
 * Android opens its USB dialog in a task of its own. A prompt opened after it comes up in the
 * app's task, in front, and answering that one returns to the app with the USB dialog alive behind
 * it and out of reach (`docs/android-terminal-findings.md` § "USB"). One lock that every prompt
 * takes rules that out. Two flags that each watch the other would let both prompts pass at once.
 */
class SystemPrompts {
    private val turn = Mutex()

    /** Show a prompt with [ask] once no other is up. The turn ends with [ask], cancelled or not. */
    suspend fun <T> alone(ask: suspend () -> T): T = turn.withLock { ask() }
}
