package racing.deadbear.wartui.ui.scan

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.LocationRemedy
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.kit.ChannelBar

/**
 * What the Scan tab draws: one case per stage of the app core's flow. Every line comes worded
 * from the model; a case only picks the fields its stage shows.
 */
@Immutable
sealed interface ScanUiState {
    /** No device, or one not yet announced: the headline, and the way to the Device tab. */
    data class NoBridge(
        val headline: TextLine,
    ) : ScanUiState

    /**
     * A device watched, no capture running. [startLock] says why Start is locked, when it is, and
     * [remedy] what the operator can do about a lost location feed.
     */
    data class Idle(
        val headline: TextLine,
        val position: TextLine,
        val startLock: TextLine?,
        val remedy: LocationRemedy?,
    ) : ScanUiState

    /**
     * A capture holding its scan for a fix. [line] and [waitedS] are absent while the capture has
     * no view to word them from. [remedy] is as [Idle]'s. [foregroundOnly] says why the scan stops
     * with the screen, and is null while the capture's service can run.
     */
    data class FixWait(
        val line: TextLine?,
        val waitedS: ULong?,
        val remedy: LocationRemedy?,
        val confirmingStop: Boolean,
        val foregroundOnly: ForegroundOnly?,
    ) : ScanUiState

    /**
     * A capture running. [sources] holds a line per receiver beside the nodes, such as the phone's
     * Wi-Fi, and is empty when only the nodes scan. [first] is the most urgent fault, or else the
     * first note, and [more] the rest of them in the same order, behind a "+N". [foregroundOnly] is
     * as [FixWait]'s.
     */
    data class Scanning(
        val headline: TextLine,
        val elapsedS: ULong?,
        val uniqueWifi: ULong,
        val uniqueBluetooth: ULong,
        val bars: List<ChannelBar>,
        val nodesLine: TextLine,
        val sources: List<TextLine>,
        val first: TextLine?,
        val more: List<TextLine>,
        val confirmingStop: Boolean,
        val foregroundOnly: ForegroundOnly?,
    ) : ScanUiState

    /** The capture committing its last batch. */
    data object Stopping : ScanUiState

    /**
     * The stopped capture's report, absent while the model carries none. [reason] says why the
     * capture stopped itself, and is null when the operator stopped the scan.
     */
    data class Summary(
        val file: String?,
        val written: ULong?,
        val dropped: ULong?,
        val reason: TextLine?,
    ) : ScanUiState
}

/** Why a capture runs only in the foreground: the Scan tab words each case differently. */
enum class ForegroundOnly {
    /** Neither a grant nor a USB link permits a service type: the operator can grant location to fix it. */
    Ungranted,

    /** Android refused the service for every type permitted: no grant fixes it. */
    Refused,
}
