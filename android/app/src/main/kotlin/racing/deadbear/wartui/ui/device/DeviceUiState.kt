package racing.deadbear.wartui.ui.device

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.BridgeCard
import racing.deadbear.wartui.core.NearbyBridge
import racing.deadbear.wartui.core.NodeCard
import racing.deadbear.wartui.core.PairingShown
import racing.deadbear.wartui.core.ReceiverCard
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.UpdateModel
import racing.deadbear.wartui.core.UpdateOffer
import racing.deadbear.wartui.core.UpdateOutcome
import racing.deadbear.wartui.platform.usb.UsbFailure

/**
 * What the Device tab draws: the stage picks the case, and whether a device is linked, since a
 * capture may run with none. Every line comes worded from the model; a case only picks the fields
 * its stage shows. The USB row is the exception: what is on the phone's port is the phone's to
 * know, as a permission is, so it comes from the USB gate.
 *
 * Every case carries the last update's outcome, which the model keeps until DISMISS: an update
 * started from an incompatible device's problem may end back at no device.
 *
 * [Connected] offers no find, nearby list or connect to another device. While a device is linked,
 * the core refuses a Connect even with the link down and retrying, so the tab offers the link line
 * and DISCONNECT. A link over USB also needs its device back on the port, which Android may ask the
 * operator for, so a device plugged in and not attached gets its row and a CONNECT there too.
 */
@Immutable
sealed interface DeviceUiState {
    /**
     * No device, or the summary of a capture that had none: the devices a survey heard or the phone
     * lists as paired, and why the last survey or connect failed. Both hold at once where the scan
     * wanted location. [searched] is false until a survey finishes, and [retryInS] counts down
     * while a find or a retry would be held. [locked] holds while a survey runs or [retryInS]
     * counts down: the core would hold a scan start then, so FIND DEVICES, the nearby rows and
     * [problem]'s buttons take no taps. A scan has no part in USB, so [locked] holds neither
     * [usb]'s CONNECT nor a USB problem's buttons. [confirming] is the update's confirmation, which
     * the problem's UPDATE opens.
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
        val outcome: UpdateOutcome?,
        val confirming: Confirming?,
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
        val outcome: UpdateOutcome?,
    ) : DeviceUiState

    /**
     * A capture from the phone's own radios runs or stops. The core refuses every connect until it
     * has, so the tab says to stop it and offers none, a device on USB included.
     */
    data class ScanningAlone(
        val outcome: UpdateOutcome?,
    ) : DeviceUiState

    /**
     * A device linked, whether its link is up or down. [tiles] holds a tile per slot, each the
     * node at that place on the board or `null` for an empty one. [picked], [skyOpen] and
     * [confirming] are the ViewModel's own state. [usb] is the device on the port while the link is
     * over USB and has lost it. CONNECT attaches it, and the link finds it by itself. [update] is
     * the model's UPDATE as it stands: its offer, the update running and the last one's outcome.
     * [settings] is the device settings page while it is open, read from the model's card and its
     * settings: the tab draws it in place of the rest.
     */
    data class Connected(
        val card: BridgeCard?,
        val update: UpdateModel,
        val nodesLine: TextLine,
        val tiles: List<NodeCard?>,
        val picked: NodeCard?,
        val receiver: ReceiverCard?,
        val skyOpen: Boolean,
        val faults: List<TextLine>,
        val notes: List<TextLine>,
        val usb: UsbRow?,
        val confirming: Confirming?,
        val settings: DeviceSettingsShown?,
    ) : DeviceUiState
}

/**
 * The device settings page: every setting the device keeps, in one place.
 *
 * [rows] are the model's rows in the device's group, as the model orders them, each with the
 * model's lock: `no device` with the link down, or the update's while one runs. Their steps are
 * staged in the core until APPLY or DISCARD, which take a tap while [dirty]. [sd] is the card's
 * line, FORMAT SD CARD shows while [canFormatSd], and [formatConfirm] is the format
 * confirmation's line while the model holds it up. The ticket its yes takes is not here: it is the
 * model's at the moment of the yes.
 *
 * Then pairing: [bonds], the model's line for the bonds the device holds, which reads unknown with
 * the link down, ALLOW A NEW PAIRING with the model's [lock] on it, and FORGET ALL PAIRINGS with
 * the model's [forgetLock]. The button reads the window's countdown while [pairing] is open, and
 * [pairingExplained] drops the 2-minute line while it is open until a pairing. [pairingOffered] is
 * the model's: whether this phone's link lets it open the window at all. FORGET ALL PAIRINGS shows
 * on every link.
 */
@Immutable
data class DeviceSettingsShown(
    val rows: List<RowCard>,
    val sd: TextLine?,
    val canFormatSd: Boolean,
    val formatConfirm: TextLine?,
    val dirty: Boolean,
    val bonds: TextLine,
    val pairing: PairingShown,
    val lock: TextLine?,
    val pairingOffered: Boolean,
    val forgetLock: TextLine?,
) {
    /** Whether ALLOW A NEW PAIRING takes a tap: only where offered, with the window closed and no lock. */
    val pairingTakesTap: Boolean get() = pairingOffered && pairing == PairingShown.Closed && lock == null

    /**
     * Whether the page explains the 2-minute window. Until a pairing, the window is open already
     * and the model's [lock] says so; the 2-minute line would contradict it.
     */
    val pairingExplained: Boolean
        get() =
            when (pairing) {
                PairingShown.Closed, is PairingShown.Open -> true
                PairingShown.UntilBonded -> false
            }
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
 * an intent takes no taps; TRY AGAIN counts [retryInS] down. [update] is the offer behind UPDATE,
 * which the model gives for an incompatible device's problem alone.
 */
@Immutable
data class ProblemShown(
    val line: TextLine,
    val detail: List<TextLine>,
    val buttons: List<RemedyButton>,
    val retryInS: UInt?,
    val locked: Boolean,
    val update: UpdateOffer? = null,
) {
    /** Whether [button] takes a tap. BLUETOOTH SETTINGS and TURN ON LOCATION only open a system screen. */
    fun enables(button: RemedyButton): Boolean =
        when (button) {
            RemedyButton.TurnOn, RemedyButton.Allow, RemedyButton.AllowLocation, RemedyButton.TryAgain -> !locked
            RemedyButton.BluetoothSettings, RemedyButton.TurnOnLocation -> true
            RemedyButton.Update -> !locked && update?.lock == null
        }
}

/** A button a problem's remedy offers. */
enum class RemedyButton { TurnOn, Allow, AllowLocation, TurnOnLocation, TryAgain, BluetoothSettings, Update }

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

    /** Update, which brings up to date what [lines] say, and does what [warning] warns of. */
    data class Update(
        val lines: List<TextLine>,
        val warning: TextLine,
    ) : Confirming

    /** Stop the update running. */
    data object StopUpdate : Confirming

    /** Forget every pairing the device keeps: the model's question first, then what follows over the link held. */
    data class ForgetPairings(
        val lines: List<TextLine>,
    ) : Confirming
}
