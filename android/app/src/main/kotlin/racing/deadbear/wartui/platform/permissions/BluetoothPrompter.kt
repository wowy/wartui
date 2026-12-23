package racing.deadbear.wartui.platform.permissions

/**
 * Asks for Bluetooth once an operator's action needs it: FIND DEVICES, a tap on a device, TRY AGAIN
 * and any other retry over Bluetooth, or START WIFI + BT with `phone Bluetooth` on. One per
 * process. SIMULATE and USB ask nothing, since neither needs the phone's radio. A message says why
 * first, as for every permission Wartui asks ([PermissionPrompter]).
 *
 * The Device tab's intent waits for the answer, since it needs the grant, then goes whatever it
 * was. Start's does not wait: the nodes scan Wi-Fi meanwhile, and the phone's scan begins once
 * Bluetooth is granted. After NO THANKS or a refusal, ALLOW BLUETOOTH is the way back: on the Device
 * tab while its connect wants the grant, and on the Scan tab while `phone Bluetooth` does, since a
 * link over USB never raises the Device tab's. Either button asks Android directly, with no
 * message: it names the permission, and the line above it says why.
 */
class BluetoothPrompter(
    gate: PermissionGate,
    skipped: SkippedMessages,
) : PermissionPrompter(AppPermission.Bluetooth, gate, skipped)
