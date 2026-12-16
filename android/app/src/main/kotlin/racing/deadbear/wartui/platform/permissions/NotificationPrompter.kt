package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.sync.Mutex

/**
 * Asks for the notification permission when a capture starts (Start, Start without a fix), after
 * location, and when UPDATE is confirmed, so the service's notification shows in the shade. One
 * per process. Nothing else asks for it: the service runs without it, and Android lists it in the
 * task manager.
 *
 * It asks only while the gate reads not asked, as [LocationPrompter] does: a dismissed dialog asks
 * again at the next action, and an answer is never asked again.
 */
class NotificationPrompter(
    private val gate: PermissionGate,
) {
    /** Held while the system's dialog is up, so two quick actions show one dialog. */
    private val asking = Mutex()

    suspend fun onAction() {
        if (!asking.tryLock()) return
        try {
            if (gate.state.value.notifications == Grant.NotAsked) gate.request(AppPermission.Notifications)
        } finally {
            asking.unlock()
        }
    }
}
