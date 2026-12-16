package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.WartuiIntent

/**
 * Connects over USB by itself when the only device on the port is one Android already lets the app
 * use: at launch with the cable in, at a plug, and as the grant arrives by Android's own offer to
 * open the app. It never raises Android's question, which is left to CONNECT.
 *
 * **Each plug is acted on once**, whatever came of it. After DISCONNECT, CANCEL or a failure the
 * device is still plugged in and granted, and only CONNECT or a replug says the operator wants it
 * again. So this lives as long as the process: a ViewModel made anew would forget the plug.
 *
 * **It never disturbs a connected device**, and a plug that finds one connected counts as acted on,
 * so that DISCONNECT does not jump to USB. A replug while the link is over USB is the gate's.
 */
class UsbAutoConnect(
    private val host: UsbHost,
    private val usb: UsbGate,
    private val core: AppCore,
    scope: CoroutineScope,
) {
    private val models = core.models

    /** The last plug acted on. One is enough: only a device alone on the port is, so any before it is unplugged. */
    private var acted: Int? = null

    /** The loop over the port. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            host.attached.collect { attached ->
                val bridge = attached.singleOrNull() ?: return@collect
                if (bridge.granted && bridge.id != acted) act(bridge.id)
            }
        }

    private suspend fun act(id: Int) {
        acted = id
        if (!models.value.takesUsb()) return
        usb.connectUntried(id) {
            // A device may have connected during the attach.
            if (models.value.takesUsb()) core.send(WartuiIntent.Device(DeviceIntent.ConnectUsb))
        }
    }
}

/**
 * Whether a USB device may take the link. A connect being made over anything else gives way, so the
 * cable wins over the remembered device's Bluetooth connect at launch.
 */
private fun AppModel.takesUsb(): Boolean =
    when (stage) {
        Stage.NO_BRIDGE -> true
        Stage.CONNECTING -> link.kind != LinkOver.USB
        Stage.IDLE, Stage.WAITING_FOR_FIX, Stage.SCANNING, Stage.STOPPING, Stage.SUMMARY, Stage.UPDATING -> false
    }
