package racing.deadbear.wartui.platform.permissions

/**
 * Asks for the notification permission when a capture starts (Start, Start without a fix), after
 * location, and when UPDATE is confirmed, so the service's notification shows in the shade. One
 * per process. Nothing else asks for it: the service runs without it, and Android lists it in the
 * task manager.
 */
class NotificationPrompter(
    gate: PermissionGate,
    skipped: SkippedMessages,
) : PermissionPrompter(AppPermission.Notifications, gate, skipped)
