package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.flow.StateFlow

/**
 * A wartui device on the phone's port. [id] names this plug: the same device plugged in again has a
 * new one. It is the host's own number, since Android may give a replugged device the id it had.
 * [granted] is whether the operator lets the app use it.
 */
data class UsbBridge(
    val id: Int,
    val granted: Boolean,
)

/** Android's USB host, as the gate sees it. Tests mock it, and never an Android type. */
interface UsbHost {
    /** Every wartui device on the port, hubs included. */
    val attached: StateFlow<List<UsbBridge>>

    /** Show Android's permission dialog for [bridge], and return what the operator answered. */
    suspend fun requestPermission(bridge: UsbBridge): Boolean

    /**
     * A descriptor of [bridge] for Rust to own, or null when Android gives none. The connection
     * behind it stays open until [release].
     */
    fun open(bridge: UsbBridge): Int?

    /** Close [fd], a descriptor Rust did not take. */
    fun close(fd: Int)

    /** The app is done with [bridge]: close its connection. */
    fun release(bridge: UsbBridge)
}

/** The binding's `UsbPorts`, as an interface this project owns: a JVM test cannot build the native object. */
interface PortsSink {
    /** Offer the device behind [fd] to the app core. Let it finish: a cancelled one may own [fd]. */
    suspend fun attach(fd: Int): AttachResult

    /** Offer nothing. */
    fun detach()
}

/** How [PortsSink.attach] ended, which says who closes the descriptor. */
sealed interface AttachResult {
    /** Rust owns the descriptor, and closes it once detached. */
    data object Attached : AttachResult

    /**
     * Rust offers no device, for [detail] when it says why. [stillYours] is whether the caller
     * closes the descriptor. When false, it is closed already, and closing it again would close
     * whatever has since opened under its number.
     */
    data class Refused(
        val stillYours: Boolean,
        val detail: String?,
    ) : AttachResult
}

/** Why a device the operator granted is not attached. */
enum class UsbFailure {
    /** Android opened nothing. */
    CouldNotOpen,

    /** What Android opened is no USB device to Rust, which never took it. */
    NotABridgePort,

    /** Rust took the device and could not use it. */
    DeviceRefused,
}

/** Where the phone's port stands. */
sealed interface UsbState {
    /** No device on the port. */
    data object Absent : UsbState

    /** More than one device, on a hub, with none attached. Which one is meant is the operator's to say. */
    data object Several : UsbState

    /**
     * One device, not attached. [refused] is whether the operator refused it since it was plugged
     * in, and [asking] whether Android's dialog is up.
     */
    data class Plugged(
        val granted: Boolean,
        val refused: Boolean,
        val asking: Boolean,
    ) : UsbState

    /** Granted, opened and handed to Rust. It holds whatever else is plugged in. */
    data object Attached : UsbState

    data class Failed(
        val why: UsbFailure,
        val detail: String?,
    ) : UsbState
}

/**
 * The phone's USB port, for a ViewModel and [UsbAutoConnect]: the operator's grant, and the device
 * handed to the app core. Opening the link over it is the app core's, by `ConnectUsb`.
 */
interface UsbGate {
    val state: StateFlow<UsbState>

    /**
     * The operator's CONNECT: ask for the device on the port if it is not granted, and attach it.
     * Returns whether it is attached, at once when it already was. A call during another for the
     * same device waits for that one's answer.
     */
    suspend fun connect(): Boolean

    /**
     * Attach the device of plug [id] with nobody having asked, for a caller that calls once a plug,
     * and run [then], which sends its `ConnectUsb`. It asks Android for nothing, so a device not
     * granted is left alone, and so is one beside another.
     *
     * [then] does not run where what follows is the operator's: where their [connect] tried this
     * plug, short of a refusal the device has since outgrown, or joined this attach, or where they
     * chose another link meanwhile ([otherLinkChosen]).
     */
    suspend fun connectUntried(
        id: Int,
        then: () -> Unit,
    )

    /**
     * The operator chose a link other than USB, so an attach that [connectUntried] has under way
     * ends with no `ConnectUsb`. Call it before the intent is sent. It does not suspend, so the
     * main thread calls it in order with its taps. The attach itself runs to its end.
     */
    fun otherLinkChosen()
}
