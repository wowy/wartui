package racing.deadbear.wartui.platform.permissions

/**
 * Asks for Bluetooth once an operator's action needs it: FIND DEVICES, a tap on a device, or TRY
 * AGAIN and any other retry over Bluetooth. One per process. SIMULATE and USB ask nothing, since
 * neither needs the phone's radio. A message says why first, as for every permission Wartui asks
 * ([PermissionPrompter]).
 *
 * The action's intent waits for the answer, since it needs the grant, then goes whatever it was.
 * After NO THANKS or a refusal, the model's ALLOW BLUETOOTH problem is the way back. That button
 * asks Android directly, with no message: it names the permission, and the problem's line already
 * says why.
 */
class BluetoothPrompter(
    gate: PermissionGate,
    skipped: SkippedMessages,
) : PermissionPrompter(AppPermission.Bluetooth, gate, skipped)
