package racing.deadbear.wartui.ui.captures

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.Allowed
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.CapturesIntent
import racing.deadbear.wartui.core.CapturesModel
import racing.deadbear.wartui.core.DeleteWhat
import racing.deadbear.wartui.core.JobModel
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.ShareTo
import racing.deadbear.wartui.core.ShareWhat
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.UploadWhich
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.files.FileLauncher
import racing.deadbear.wartui.platform.files.SaveResult
import racing.deadbear.wartui.platform.files.SharedFiles

/**
 * The Captures tab's state, from the app core's model, and its taps, as intents.
 *
 * It adds no rule: which actions are open, and why not, come from each card's `can`. A tap on a
 * locked action sends nothing and shows the card's reason. What it keeps of its own is what the
 * core has no word for: the row expanded, the reason shown, the share and bulk-delete choices
 * asked, and what the last save or share came to.
 *
 * **Nothing uploads without the operator's yes.** [confirmUpload] is the one place
 * `ConfirmUpload` is built, and the upload sheet's UPLOAD its one caller. It sends only while the
 * model still asks with the ticket the sheet showed, so a sheet restored after a rotation or a
 * process death, or a tap landing after the model moved on, sends nothing.
 *
 * A `ShareReady` is launched once per ticket, and dismissed in the core at once: the files go to
 * the [FileLauncher], which waits for the app to be in the foreground before it opens anything.
 */
class CapturesViewModel(
    private val core: AppCore,
    private val files: FileLauncher,
) : ViewModel() {
    private val local = MutableStateFlow(Local())

    private val captures = core.models.map { it.captures }.distinctUntilChanged()

    val uiState: StateFlow<CapturesUiState> =
        combine(captures, local, ::capturesUiState)
            .stateIn(viewModelScope, SharingStarted.Eagerly, capturesUiState(core.models.value.captures, local.value))

    init {
        viewModelScope.launch {
            captures.map { it.job }.distinctUntilChanged().collect { job ->
                if (job is JobModel.ShareReady) handOn(job)
            }
        }
        // A row that leaves the list is forgotten, with its reason and any share asked of it.
        viewModelScope.launch {
            captures.map { model -> model.rows.map { it.capture }.toSet() }.distinctUntilChanged().collect { names ->
                local.update { it.forgetting(names) }
            }
        }
    }

    /** The tab was opened: read the captures again. */
    fun opened() = send(CapturesIntent.Refresh)

    /** Expand [capture]'s row, or collapse it if it is the one expanded. */
    fun toggle(capture: String) {
        act { it.copy(expanded = if (it.expanded == capture) null else capture) }
    }

    /**
     * Show [capture] on the Map tab. True when it was sent, and the screen switches tab; false
     * when the card locks it, and its reason shows.
     */
    fun map(capture: String): Boolean = guarded(capture, Allowed::map) { core.send(WartuiIntent.Map(MapIntent.Show(capture))) }

    fun upload(capture: String) {
        guarded(capture, Allowed::upload) { send(CapturesIntent.PrepareUpload(UploadWhich.One(capture))) }
    }

    fun export(capture: String) {
        guarded(capture, Allowed::export) { send(CapturesIntent.Export(capture)) }
    }

    /** Ask to delete [capture]. The model's confirm follows; nothing goes until [confirmDelete]. */
    fun delete(capture: String) {
        guarded(capture, Allowed::delete) { send(CapturesIntent.Delete(DeleteWhat.Capture(capture))) }
    }

    /** Ask to delete [capture]'s export. The model's confirm follows, as for [delete]. */
    fun deleteExport(capture: String) {
        guarded(capture, Allowed::deleteExport) { send(CapturesIntent.Delete(DeleteWhat.ExportsOf(capture))) }
    }

    /** Ask which of [capture]'s files go [to] the share sheet or the picker. */
    fun askShare(
        capture: String,
        to: ShareTo,
    ) {
        if (card(capture) == null) return
        act { it.copy(asking = Asking.ShareWhat(capture, to, shown = null)) }
    }

    /** The share choice: [what] of the capture asked about, unless its own `can` entry locks it. */
    fun share(what: ShareWhat) {
        val asking = local.value.asking as? Asking.ShareWhat ?: return
        val card = card(asking.capture)
        if (card == null) {
            closeAsking()
            return
        }
        val lock =
            when (what) {
                ShareWhat.DATABASE -> card.can.shareDatabase
                ShareWhat.EXPORT -> card.can.shareExport
            }
        if (lock != null) {
            local.update { it.copy(asking = asking.copy(shown = lock)) }
            return
        }
        send(CapturesIntent.PrepareShare(asking.capture, what, asking.to))
        closeAsking()
    }

    fun uploadAllNew() {
        act { it }
        send(CapturesIntent.PrepareUpload(UploadWhich.AllNew))
    }

    fun askBulkDelete() {
        act { it.copy(asking = Asking.BulkDelete) }
    }

    /** The bulk delete picked. The model's confirm follows, with its count. */
    fun bulkDelete(what: BulkDelete) {
        val delete =
            when (what) {
                BulkDelete.AllExports -> DeleteWhat.AllExports
                BulkDelete.Everything -> DeleteWhat.Everything
            }
        send(CapturesIntent.Delete(delete))
        closeAsking()
    }

    /** The share or bulk-delete choice put away unanswered. */
    fun closeAsking() {
        local.update { it.copy(asking = null) }
    }

    /** The operator's yes to the delete confirm drawn with [ticket], while the model still asks it. */
    fun confirmDelete(ticket: ULong) {
        val job = core.models.value.captures.job
        if (job is JobModel.DeleteConfirm && job.ticket == ticket) send(CapturesIntent.ConfirmDelete(ticket))
    }

    /** No, or the delete sheet swiped away. */
    fun cancelDelete() = send(CapturesIntent.CancelDelete)

    /**
     * The operator's yes to the upload confirm drawn with [ticket], while the model still asks it.
     * The upload sheet's UPLOAD is its one caller.
     */
    fun confirmUpload(ticket: ULong) {
        val job = core.models.value.captures.job
        if (job is JobModel.UploadConfirm && job.ticket == ticket) send(CapturesIntent.ConfirmUpload(ticket))
    }

    /** CANCEL, or the upload sheet swiped away, while it prepares or asks. */
    fun cancelUpload() = send(CapturesIntent.CancelUpload)

    /** STOP: the upload ends before its next capture. */
    fun stopUpload() = send(CapturesIntent.StopUpload)

    /** CLOSE on an ended job, or on the save's or the share's line. */
    fun dismissJob() {
        local.update { it.copy(told = null) }
        send(CapturesIntent.DismissJob)
    }

    /** Hands [ready]'s files to the launcher, once per ticket, and puts the job away in the core. */
    private fun handOn(ready: JobModel.ShareReady) {
        if (ready.ticket in local.value.launched) return
        local.update { it.copy(launched = it.launched + ready.ticket) }
        send(CapturesIntent.DismissJob)
        val shared = SharedFiles(ready.paths, ready.mime)
        viewModelScope.launch {
            val told =
                when (ready.to) {
                    ShareTo.SHARE -> {
                        if (files.share(shared)) null else JobLine.NotShared
                    }

                    ShareTo.SAVE -> {
                        when (val saved = files.save(shared)) {
                            is SaveResult.Saved -> JobLine.Saved(saved.count)
                            SaveResult.Canceled -> null
                            SaveResult.Failed -> JobLine.NotSaved
                        }
                    }
                }
            told?.let { line -> local.update { it.copy(told = line) } }
        }
    }

    /**
     * Runs [open] when [capture]'s card leaves [entry] open, else shows the card's reason. True
     * when it ran.
     */
    private fun guarded(
        capture: String,
        entry: (Allowed) -> TextLine?,
        open: () -> Unit,
    ): Boolean {
        val card = card(capture) ?: return false
        val lock = entry(card.can)
        act { if (lock != null) it.copy(lockShown = LockShown(capture, lock)) else it }
        if (lock == null) open()
        return lock == null
    }

    /** A new action: the last reason and the last save's line go, then [change] applies. */
    private fun act(change: (Local) -> Local) {
        local.update { change(it.copy(lockShown = null, told = null)) }
    }

    private fun card(capture: String): CaptureCard? =
        core.models.value.captures.rows
            .firstOrNull { it.capture == capture }

    private fun send(intent: CapturesIntent) = core.send(WartuiIntent.Captures(intent))
}

/** The bulk deletes the sheet offers. */
enum class BulkDelete { AllExports, Everything }

/** A choice asked of the operator that the core holds no state for. */
private sealed interface Asking {
    data class ShareWhat(
        val capture: String,
        val to: ShareTo,
        val shown: TextLine?,
    ) : Asking

    data object BulkDelete : Asking
}

/** A locked action's reason, under [capture]'s actions. */
private data class LockShown(
    val capture: String,
    val line: TextLine,
)

/** What the ViewModel keeps of its own. [launched] is every `ShareReady` ticket already handed on. */
private data class Local(
    val expanded: String? = null,
    val lockShown: LockShown? = null,
    val asking: Asking? = null,
    val told: JobLine? = null,
    val launched: Set<ULong> = emptySet(),
) {
    fun forgetting(names: Set<String>): Local {
        val share = asking as? Asking.ShareWhat
        return copy(
            expanded = expanded?.takeIf { it in names },
            lockShown = lockShown?.takeIf { it.capture in names },
            asking = if (share != null && share.capture !in names) null else asking,
        )
    }
}

private fun capturesUiState(
    model: CapturesModel,
    local: Local,
): CapturesUiState {
    if (!model.loaded) return CapturesUiState.Loading
    val started = { capture: String ->
        model.rows
            .firstOrNull { it.capture == capture }
            ?.started
            ?.text ?: capture
    }
    val (jobLine, jobSheet) = job(model.job, started)
    val asked =
        when (val asking = local.asking) {
            null -> {
                null
            }

            Asking.BulkDelete -> {
                CapturesSheet.BulkDelete
            }

            is Asking.ShareWhat -> {
                model.rows.firstOrNull { it.capture == asking.capture }?.let { card ->
                    CapturesSheet.ShareWhat(
                        capture = asking.capture,
                        to = asking.to,
                        databaseLock = card.can.shareDatabase,
                        exportLock = card.can.shareExport,
                        shown = asking.shown,
                    )
                }
            }
        }
    return CapturesUiState.Loaded(
        error = model.error,
        rows =
            model.rows.map { card ->
                CaptureRow(
                    card = card,
                    expanded = card.capture == local.expanded,
                    lock = local.lockShown?.takeIf { it.capture == card.capture }?.line,
                )
            },
        jobLine = jobLine ?: local.told,
        // The model's sheet wins: it is what the core waits on.
        sheet = jobSheet ?: asked,
    )
}

/** The line or the sheet [job] shows, the capture named by when it [started]. */
private fun job(
    job: JobModel?,
    started: (String) -> String,
): Pair<JobLine?, CapturesSheet?> {
    val line = { it: JobLine -> it to null }
    val sheet = { it: CapturesSheet -> null to it }
    val upload = { it: UploadStage -> sheet(CapturesSheet.Upload(it)) }
    return when (job) {
        null -> null to null

        is JobModel.Exporting -> line(JobLine.Exporting(started(job.capture)))

        is JobModel.Exported -> line(JobLine.Ended(job.line))

        is JobModel.DeleteConfirm -> sheet(CapturesSheet.Delete(job.ticket, job.line))

        is JobModel.Deleted -> line(JobLine.Ended(job.line))

        is JobModel.UploadPreparing -> upload(UploadStage.UploadPreparing(job.captures.toInt()))

        is JobModel.UploadConfirm -> upload(UploadStage.UploadConfirm(job.ticket, job.sites, job.notes))

        is JobModel.UploadRefused -> upload(UploadStage.UploadRefused(job.lines, job.needsKeys))

        is JobModel.Uploading -> upload(UploadStage.Uploading(job.progress))

        is JobModel.Uploaded -> upload(UploadStage.Uploaded(job.outcome))

        is JobModel.SharePreparing -> line(JobLine.Preparing(started(job.capture)))

        // Handed on by the ViewModel and dismissed at once: it draws nothing.
        is JobModel.ShareReady -> null to null

        is JobModel.Failed -> line(JobLine.Ended(job.line))
    }
}
