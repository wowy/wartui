package racing.deadbear.wartui.platform.permissions

/**
 * Asks for location once an operator's action needs it: Start, Start without a fix, opening the
 * Map tab, save for offline's REFRESH, or FIND DEVICES, a tap on a device and a retry over
 * Bluetooth, since Android gives a search for the device no results without it. One per process.
 * USB and Simulate ask nothing, since neither searches. A message says why first, as for every
 * permission Wartui asks ([PermissionPrompter]).
 *
 * No model state stands in for the operator's say-so. A remembered device connects at launch and
 * reaches a stage that wants location, so asking when the model first wants it would prompt with
 * nobody having acted. So the prompter never watches the model; each action calls [onAction].
 *
 * After any answer it asks no more: the Scan tab's remedy and the Device tab's are the way back.
 */
class LocationPrompter(
    gate: PermissionGate,
    skipped: SkippedMessages,
) : PermissionPrompter(AppPermission.Location, gate, skipped)
