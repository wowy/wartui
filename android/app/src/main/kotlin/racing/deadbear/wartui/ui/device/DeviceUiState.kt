package racing.deadbear.wartui.ui.device

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.BridgeCard
import racing.deadbear.wartui.core.NearbyBridge
import racing.deadbear.wartui.core.NodeCard
import racing.deadbear.wartui.core.ReceiverCard
import racing.deadbear.wartui.core.TextLine

/**
 * What the Device tab draws: the stage picks the case. Every line comes worded from the model; a
 * case only picks the fields its stage shows.
 *
 * [Connected] offers no find, nearby list or connect. While a device is linked, the core refuses
 * a Connect even with the link down and retrying, so the tab offers only the link line and
 * DISCONNECT.
 */
@Immutable
sealed interface DeviceUiState {
    /**
     * No device: the devices nearby, and why the last survey or connect failed. [searched] is
     * false until a survey finishes, and [retryInS] counts down while a find or a retry would be
     * held. [locked] holds while a survey runs or [retryInS] counts down: the core would hold a
     * scan start then, so FIND DEVICES, the nearby rows and [problem]'s buttons take no taps.
     */
    data class Finding(
        val nearby: List<NearbyBridge>,
        val searched: Boolean,
        val searching: Boolean,
        val retryInS: UInt?,
        val locked: Boolean,
        val problem: ProblemShown?,
        val showSimulate: Boolean,
    ) : DeviceUiState

    /** The ready wait: its steps, newest last, and a problem that came during it. */
    data class Connecting(
        val progress: List<TextLine>,
        val problem: ProblemShown?,
    ) : DeviceUiState

    /**
     * A device linked, whether its link is up or down. [tiles] holds a tile per slot, each the
     * node at that place on the board or `null` for an empty one. [picked], [skyOpen] and
     * [confirming] are the ViewModel's own state.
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
        val confirming: Confirming?,
    ) : DeviceUiState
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
