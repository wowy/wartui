package racing.deadbear.wartui.ui.captures

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.ShareTo
import racing.deadbear.wartui.core.SiteProgress
import racing.deadbear.wartui.core.SiteSummary
import racing.deadbear.wartui.core.TextLine

/**
 * What the Captures tab draws. Every line comes worded from the app core's model, but for the
 * phone's own words for a save or a share, which the core never sees, and the export's heading.
 */
@Immutable
sealed interface CapturesUiState {
    /** The directory not read yet: the tab's frame alone. */
    data object Loading : CapturesUiState

    /**
     * The directory read. [error] is why it could not be, in place of the list. [jobLine] is the
     * line of a job that names no capture in the list, under the list's buttons, and [sheet] the
     * sheet up, if any.
     */
    data class Loaded(
        val error: TextLine?,
        val rows: List<CaptureRow>,
        val jobLine: JobLine?,
        val sheet: CapturesSheet?,
    ) : CapturesUiState
}

/**
 * One capture: its [card], whether its actions are open, the [lock] reason a tap asked for, and
 * the [job] of its own, drawn in the row where the operator tapped.
 */
@Immutable
data class CaptureRow(
    val card: CaptureCard,
    val expanded: Boolean,
    val lock: TextLine?,
    val job: RowJob?,
)

/** What a save or a share came to, in the phone's own words: the core never sees it. */
@Immutable
sealed interface Handed {
    /** A save that copied [count] files. */
    data class Saved(
        val count: Int,
    ) : Handed

    /** A save that failed. Why is in the log. */
    data object NotSaved : Handed

    /** A share no app could take. */
    data object NotShared : Handed
}

/** A job of one capture's, under its row's site lines. */
@Immutable
sealed interface RowJob {
    data object Exporting : RowJob

    /** A share or a save being readied. */
    data object Preparing : RowJob

    /** An export that ended, its counts as the model words them, and the CSV's share and save. */
    data class Exported(
        val line: TextLine,
    ) : RowJob

    /** What the save or share asked from this row came to. */
    data class Told(
        val handed: Handed,
    ) : RowJob
}

/** The one line a job leaves over the list, when it names no capture the list shows. */
@Immutable
sealed interface JobLine {
    /** An export under way, of the capture by its file [name]. */
    data class Exporting(
        val name: String,
    ) : JobLine

    /** A share or a save being readied, of the capture by its file [name]. */
    data class Preparing(
        val name: String,
    ) : JobLine

    /** A job that ended, as the model words it. */
    data class Ended(
        val line: TextLine,
    ) : JobLine

    /** What a save or a share came to, its capture unknown or gone from the list. */
    data class Told(
        val handed: Handed,
    ) : JobLine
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

    /**
     * Being sent. [sent] once every site has its data: the sheet may then close, and the upload
     * ends on a notice. Until then it cannot be put away.
     */
    data class Uploading(
        val progress: List<SiteProgress>,
        val sent: Boolean,
    ) : UploadStage

    /** Ended: each site's outcome. */
    data class Uploaded(
        val outcome: List<TextLine>,
    ) : UploadStage
}
