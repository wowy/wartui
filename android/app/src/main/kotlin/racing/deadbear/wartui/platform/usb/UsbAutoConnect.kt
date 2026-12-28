package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.inCaptureWithNoDevice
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
 *
 * **A capture with no device holds a plug back**, through its summary too: the core refuses every
 * connect while it runs, and one at the summary would take the summary off the screen. A held plug
 * is taken once DONE leaves the summary, with no replug. Where the operator connects something from
 * the summary instead, it counts as acted on, so the cable never takes the link from that choice.
 * So the loop follows the models as well as the port.
 *
 * **A plug whose `ConnectUsb` that capture refused is held too.** START can reach the core first,
 * before a model shows it. The model after the one it was sent at tells: a refusal shows the capture,
 * and a connect the core took shows something else first, even one that failed at once. So any other
 * model leaves the plug acted on. That can leave a refused plug to CONNECT, which is better than
 * connecting one the operator is done with.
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

    /** The plug a capture with no device holds back. One is enough, as for [acted]. */
    private var held: Int? = null

    /** The `ConnectUsb` sent last, until a later model says what came of it. */
    private var sent: Sent? = null

    /** The loop over the port and the models. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            combine(host.attached, models) { attached, _ -> attached }.collect { attached ->
                // The latest model, not the one combined, which may be from before the capture.
                val model = models.value
                val holds = model.inCaptureWithNoDevice()
                settle(model)
                if (!holds) release(model.stage)
                val bridge = attached.singleOrNull() ?: return@collect
                if (!bridge.granted || bridge.id == acted) return@collect
                if (holds) held = bridge.id else act(bridge.id)
            }
        }

    /** The capture that held a plug is over, at [stage]. Any but no device is the operator's choice of a link. */
    private fun release(stage: Stage) {
        if (stage != Stage.NO_BRIDGE) held?.let { acted = it }
        held = null
    }

    /** What [model] says of the `ConnectUsb` sent last, if it is later than the one it was sent at. */
    private fun settle(model: AppModel) {
        val last = sent?.takeIf { it.at != model } ?: return
        sent = null
        if (model.inCaptureWithNoDevice()) hold(last.id)
    }

    /** Plug [id] was not acted on after all: a capture with no device holds it back. */
    private fun hold(id: Int) {
        acted = null
        held = id
    }

    private suspend fun act(id: Int) {
        acted = id
        // An earlier plug's says nothing of this one.
        sent = null
        if (!models.value.takesUsb()) return
        usb.connectUntried(id) {
            // A device may have connected during the attach, or a capture with none started.
            val model = models.value
            when {
                model.takesUsb() -> {
                    sent = Sent(id, at = model)
                    core.send(WartuiIntent.Device(DeviceIntent.ConnectUsb))
                }

                model.inCaptureWithNoDevice() -> {
                    hold(id)
                }
            }
        }
    }
}

/** A `ConnectUsb` sent for plug [id], when [at] was the latest model. */
private class Sent(
    val id: Int,
    val at: AppModel,
)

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
