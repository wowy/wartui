package racing.deadbear.wartui.ui.device

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.BridgeCard
import racing.deadbear.wartui.core.NearbyBridge
import racing.deadbear.wartui.core.NodeCard
import racing.deadbear.wartui.core.ReceiverCard
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.platform.usb.UsbFailure

/**
 * What the Device tab draws: the stage picks the case. Every line comes worded from the model; a
 * case only picks the fields its stage shows. The USB row is the exception: what is on the phone's
 * port is the phone's to know, as a permission is, so it comes from the USB gate.
 *
 * [Connected] offers no find, nearby list or connect to another device. While a device is linked,
 * the core refuses a Connect even with the link down and retrying, so the tab offers the link line
 * and DISCONNECT. A link over USB also needs its device back on the port, which Android may ask the
 * operator for, so a device plugged in and not attached gets its row and a CONNECT there too.
 */
@Immutable
sealed interface DeviceUiState {
    /**
     * No device: the devices nearby, and why the last survey or connect failed. [searched] is
     * false until a survey finishes, and [retryInS] counts down while a find or a retry would be
     * held. [locked] holds while a survey runs or [retryInS] counts down: the core would hold a
     * scan start then, so FIND DEVICES, the nearby rows and [problem]'s buttons take no taps. A
     * scan has no part in USB, so [locked] holds neither [usb]'s CONNECT nor a USB problem's
     * buttons.
     */
    data class Finding(
        val nearby: List<NearbyBridge>,
        val searched: Boolean,
        val searching: Boolean,
        val retryInS: UInt?,
        val locked: Boolean,
        val problem: ProblemShown?,
        val usb: UsbRow?,
        val showSimulate: Boolean,
    ) : DeviceUiState

    /**
     * The ready wait: its steps, newest last, and a problem that came during it. [usb] offers the
     * device on USB in place of the link being opened. It is null once that link is the USB one and
     * the device is attached: CONNECT would only open it again from the start.
     */
    data class Connecting(
        val progress: List<TextLine>,
        val problem: ProblemShown?,
        val usb: UsbRow?,
    ) : DeviceUiState

    /**
     * A device linked, whether its link is up or down. [tiles] holds a tile per slot, each the
     * node at that place on the board or `null` for an empty one. [picked], [skyOpen] and
     * [confirming] are the ViewModel's own state. [usb] is the device on the port while the link is
     * over USB and has lost it. CONNECT attaches it, and the link finds it by itself.
     */
    data class Connected(
        val card: BridgeCard?,
        val nodesLine: TextLine,
        val tiles: List<NodeCard?>,
        val picked: NodeCard?,
        val receiver: ReceiverCard?,
        val skyOpen: Boolean,
        val faults: List<TextLine>,
        val notes: List<TextLine>,
        val usb: UsbRow?,
        val confirming: Confirming?,
    ) : DeviceUiState
}

/** The device on the phone's USB port. With none there the tab draws no row. */
@Immutable
sealed interface UsbRow {
    /**
     * A device to connect to. [refused] is whether the operator refused Android's permission since
     * it was plugged in, and CONNECT asks again. [locked] holds CONNECT while Android's dialog is
     * up.
     */
    data class Plugged(
        val refused: Boolean,
        val locked: Boolean,
    ) : UsbRow

    /** Two devices on a hub. The operator unplugs one, so nothing is offered to tap. */
    data object Several : UsbRow

    /** A device that could not be used, for [detail] when the app core says why. CONNECT tries again. */
    data class Failed(
        val why: UsbFailure,
        val detail: String?,
    ) : UsbRow
}

/**
 * The model's problem with the buttons its remedy gives. While [locked], every button that sends
 * an intent takes no taps; TRY AGAIN counts [retryInS] down.
 */
@Immutable
data class ProblemShown(
    val line: TextLine,
    val detail: List<TextLine>,
    val buttons: List<RemedyButton>,
    val retryInS: UInt?,
    val locked: Boolean,
) {
    /** Whether [button] takes a tap. BLUETOOTH SETTINGS only opens a system screen. */
    fun enables(button: RemedyButton): Boolean =
        when (button) {
            RemedyButton.TurnOn, RemedyButton.Allow, RemedyButton.TryAgain -> !locked
            RemedyButton.BluetoothSettings -> true
        }
}

/** A button a problem's remedy offers. */
enum class RemedyButton { TurnOn, Allow, TryAgain, BluetoothSettings }

/** The confirmation that is up. */
@Immutable
sealed interface Confirming {
    /** Power-cycle the node labeled [label]. */
    data class PowerCycle(
        val label: String,
    ) : Confirming

    /** Disconnect, which ends what [line] says. */
    data class Disconnect(
        val line: TextLine,
    ) : Confirming
}
