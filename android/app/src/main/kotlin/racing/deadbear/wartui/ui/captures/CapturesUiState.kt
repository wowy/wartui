package racing.deadbear.wartui.ui.captures

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.ShareTo
import racing.deadbear.wartui.core.SiteProgress
import racing.deadbear.wartui.core.SiteSummary
import racing.deadbear.wartui.core.TextLine

/**
 * What the Captures tab draws. Every line comes worded from the app core's model, but for the
 * phone's own words for a save or a share, which the core never sees.
 */
@Immutable
sealed interface CapturesUiState {
    /** The directory not read yet: the tab's frame alone. */
    data object Loading : CapturesUiState

    /**
     * The directory read. [error] is why it could not be, in place of the list. [jobLine] is the
     * job's line under the list's buttons, and [sheet] the sheet up, if any.
     */
    data class Loaded(
        val error: TextLine?,
        val rows: List<CaptureRow>,
        val jobLine: JobLine?,
        val sheet: CapturesSheet?,
    ) : CapturesUiState
}

/** One capture: its [card], whether its actions are open, and the [lock] reason a tap asked for. */
@Immutable
data class CaptureRow(
    val card: CaptureCard,
    val expanded: Boolean,
    val lock: TextLine?,
)

/** The one line a job leaves on the list. */
@Immutable
sealed interface JobLine {
    /** An export under way, of the capture that [started] then. */
    data class Exporting(
        val started: String,
    ) : JobLine

    /** A share or a save being readied, of the capture that [started] then. */
    data class Preparing(
        val started: String,
    ) : JobLine

    /** A job that ended, as the model words it. */
    data class Ended(
        val line: TextLine,
    ) : JobLine

    /** A save that copied [count] files. */
    data class Saved(
        val count: Int,
    ) : JobLine

    /** A save that failed. Why is in the log. */
    data object NotSaved : JobLine

    /** A share no app could take. */
    data object NotShared : JobLine
}

/** The sheet up over the list. */
@Immutable
sealed interface CapturesSheet {
    /** The model's delete confirm, answered with its [ticket]. */
    data class Delete(
        val ticket: ULong,
        val line: TextLine,
    ) : CapturesSheet

    /**
     * Which of [capture]'s files to send [to] the share sheet or the picker. Each choice is locked
     * by its own entry in the card's `can`, and [shown] is the reason a tap on a locked one asked
     * for.
     */
    data class ShareWhat(
        val capture: String,
        val to: ShareTo,
        val databaseLock: TextLine?,
        val exportLock: TextLine?,
        val shown: TextLine?,
    ) : CapturesSheet

    /** The bulk deletes: every export, or everything. */
    data object BulkDelete : CapturesSheet

    /** The upload, at the model's [stage]. */
    data class Upload(
        val stage: UploadStage,
    ) : CapturesSheet
}

/** An upload's stages, named as the model's jobs are. */
@Immutable
sealed interface UploadStage {
    /** [captures] captures being prepared. */
    data class UploadPreparing(
        val captures: Int,
    ) : UploadStage

    /** Waiting for the operator's yes to [sites], answered with [ticket]. */
    data class UploadConfirm(
        val ticket: ULong,
        val sites: List<SiteSummary>,
        val notes: List<TextLine>,
    ) : UploadStage

    /** Nothing to confirm, and why. [needsKeys] when the fix is the Settings tab's keys. */
    data class UploadRefused(
        val lines: List<TextLine>,
        val needsKeys: Boolean,
    ) : UploadStage

    /** Being sent. The sheet cannot be put away until it ends. */
    data class Uploading(
        val progress: List<SiteProgress>,
    ) : UploadStage

    /** Ended: each site's outcome. */
    data class Uploaded(
        val outcome: List<TextLine>,
    ) : UploadStage
}
