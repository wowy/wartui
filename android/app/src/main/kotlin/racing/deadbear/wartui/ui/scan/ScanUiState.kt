package racing.deadbear.wartui.ui.scan

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.LocationRemedy
import racing.deadbear.wartui.core.StartLock
import racing.deadbear.wartui.core.SummaryModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.kit.ChannelBar

/**
 * What the Scan tab draws: one case per stage of the app core's flow. Every line comes worded
 * from the model; a case only picks the fields its stage shows.
 */
@Immutable
sealed interface ScanUiState {
    /**
     * No device, or one still connecting: a scan from the phone's own radios, and the way to the
     * Device tab. The header's link line, right above, says how the link stands. [noDevice] says the
     * phone's radios are all there is, and is null when no such scan could start. [startLock] is as
     * [Idle]'s, though here each START may have a reason of its own. It carries no position: the
     * core has none to word before a capture or a device. [remedy] is what the operator can do about
     * a location the phone withholds, and [allowBluetooth] is as [Idle]'s.
     */
    data class NoBridge(
        val noDevice: TextLine?,
        val startLock: StartLock,
        val remedy: LocationRemedy?,
        val allowBluetooth: Boolean,
    ) : ScanUiState

    /**
     * A device watched, no capture running. [startLock] says why each START is locked, when it is,
     * and [remedy] what the operator can do about a lost location feed. [allowBluetooth] offers the
     * grant `phone Bluetooth` lacks, where START would not ask for it.
     */
    data class Idle(
        val headline: TextLine,
        val position: TextLine,
        val startLock: StartLock,
        val remedy: LocationRemedy?,
        val allowBluetooth: Boolean,
    ) : ScanUiState

    /**
     * A capture holding its scan for a fix. [line] and [waitedS] are absent while the capture has
     * no view to word them from. [noDevice] says only the phone's radios scan, and is null with a
     * device. [remedy] is as [Idle]'s. [allowBluetooth] offers the grant this capture lacks to take
     * its Bluetooth from the phone. [foregroundOnly] says why the scan stops with the screen, and is
     * null while the capture's service can run.
     */
    data class FixWait(
        val line: TextLine?,
        val waitedS: ULong?,
        val noDevice: TextLine?,
        val remedy: LocationRemedy?,
        val allowBluetooth: Boolean,
        val confirmingStop: Boolean,
        val foregroundOnly: ForegroundOnly?,
    ) : ScanUiState

    /**
     * A capture running. [nodesLine] counts the device's nodes, and is null with no device, when
     * [noDevice] says only the phone's radios scan. [sources] holds a line per receiver beside the
     * nodes, such as the phone's Wi-Fi, and is empty when only the nodes scan. [first] is the most
     * urgent fault, or else the first note, and [more] the rest of them in the same order, behind a
     * "+N". [uniqueBluetooth] is null when the capture scans Wi-Fi only, so no count stands at zero
     * for a scan nobody asked for. [uniqueCells] is null when nothing on the phone hears cell
     * towers. [allowBluetooth] and [foregroundOnly] are as [FixWait]'s.
     */
    data class Scanning(
        val headline: TextLine,
        val elapsedS: ULong?,
        val uniqueWifi: ULong,
        val uniqueBluetooth: ULong?,
        val uniqueCells: ULong?,
        val bars: List<ChannelBar>,
        val nodesLine: TextLine?,
        val noDevice: TextLine?,
        val sources: List<TextLine>,
        val allowBluetooth: Boolean,
        val first: TextLine?,
        val more: List<TextLine>,
        val confirmingStop: Boolean,
        val foregroundOnly: ForegroundOnly?,
    ) : ScanUiState

    /** The capture committing its last batch. */
    data object Stopping : ScanUiState

    /**
     * The stopped capture's [report]: what it heard, its file, and why it stopped itself when it
     * did. Null while the model carries none, and then there is no capture to upload.
     */
    data class Summary(
        val report: SummaryReport?,
    ) : ScanUiState
}

/** A stopped capture as the core reports it, and whether its UPLOAD takes a tap. */
@Immutable
data class SummaryReport(
    val capture: SummaryModel,
    val upload: SummaryUpload,
)

/** The summary's UPLOAD, as the capture's own card on the Captures tab has it. */
sealed interface SummaryUpload {
    data object Open : SummaryUpload

    /** The captures are read again after a stop, and until then no card says whether this one uploads. */
    data object Unlisted : SummaryUpload

    /** The card locks it, for [reason]. */
    data class Locked(
        val reason: TextLine,
    ) : SummaryUpload
}

/** Why a capture runs only in the foreground: the Scan tab words each case differently. */
enum class ForegroundOnly {
    /** Neither a grant nor a USB link permits a service type: the operator can grant location to fix it. */
    Ungranted,

    /** Android refused the service for every type permitted: no grant fixes it. */
    Refused,
}
