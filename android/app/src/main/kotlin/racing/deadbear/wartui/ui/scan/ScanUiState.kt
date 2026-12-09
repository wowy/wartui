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
     * no view to word them from. [remedy] is as [Idle]'s. [foregroundOnly] says no grant lets the
     * capture's service run, or Android refused it, so the scan stops with the screen.
     */
    data class FixWait(
        val line: TextLine?,
        val waitedS: ULong?,
        val remedy: LocationRemedy?,
        val confirmingStop: Boolean,
        val foregroundOnly: Boolean,
    ) : ScanUiState

    /**
     * A capture running. [first] is the most urgent fault, or else the first note, and [more] the
     * rest of them in the same order, behind a "+N". [foregroundOnly] is as [FixWait]'s.
     */
    data class Scanning(
        val headline: TextLine,
        val elapsedS: ULong?,
        val uniqueWifi: ULong,
        val uniqueBluetooth: ULong,
        val bars: List<ChannelBar>,
        val nodesLine: TextLine,
        val first: TextLine?,
        val more: List<TextLine>,
        val confirmingStop: Boolean,
        val foregroundOnly: Boolean,
    ) : ScanUiState

    /** The capture committing its last batch. */
    data object Stopping : ScanUiState

    /** The stopped capture's report, absent while the model carries none. */
    data class Summary(
        val file: String?,
        val written: ULong?,
        val dropped: ULong?,
    ) : ScanUiState
}
