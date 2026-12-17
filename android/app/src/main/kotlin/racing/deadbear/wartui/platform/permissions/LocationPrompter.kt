package racing.deadbear.wartui.platform.permissions

/**
 * Asks for location once an operator's action needs it: Start, Start without a fix, opening the
 * Map tab, or keep for offline's REFRESH. One per process. Connecting a device (Connect, Simulate)
 * asks no location, since nothing needs the phone's position until a capture starts, the map opens
 * or a keep centers on it. A message says why first, as for every permission Wartui asks
 * ([PermissionPrompter]).
 *
 * No model state stands in for the operator's say-so. A remembered device connects at launch and
 * reaches a stage that wants location, so asking when the model first wants it would prompt with
 * nobody having acted. So the prompter never watches the model; each action calls [onAction].
 *
 * After any answer it asks no more: the Scan tab's remedy is the way back.
 */
class LocationPrompter(
    gate: PermissionGate,
    skipped: SkippedMessages,
) : PermissionPrompter(AppPermission.Location, gate, skipped)
