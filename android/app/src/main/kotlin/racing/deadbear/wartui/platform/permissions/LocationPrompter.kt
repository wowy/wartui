package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.sync.Mutex

/**
 * Asks for location once an operator's action needs it: Start, Start without a fix, opening the
 * Map tab, or keep for offline's REFRESH. One per process. Connecting a device (Connect, Simulate)
 * asks no location, since nothing needs the phone's position until a capture starts, the map opens
 * or a keep centers on it.
 *
 * No model state stands in for the operator's say-so. A remembered device connects at launch and
 * reaches a stage that wants location, so asking when the model first wants it would prompt with
 * nobody having acted. So the prompter never watches the model; each action calls [onAction].
 *
 * It asks only while the gate reads not asked. A dismissed dialog answers nothing, so the next
 * action asks again. After any answer it asks no more: the Scan tab's remedy is the way back.
 */
class LocationPrompter(
    private val gate: PermissionGate,
) {
    /** Held while the system's dialog is up, so two quick taps show one dialog. */
    private val asking = Mutex()

    suspend fun onAction() {
        if (!asking.tryLock()) return
        try {
            if (gate.state.value.location == Grant.NotAsked) gate.request(AppPermission.Location)
        } finally {
            asking.unlock()
        }
    }
}
