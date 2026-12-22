package racing.deadbear.wartui.ui.captures

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.Allowed
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.ShareTo
import racing.deadbear.wartui.core.ShareWhat
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.kit.WartuiSheet
import racing.deadbear.wartui.ui.kit.WartuiSheetContent
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.ui.toKit
import racing.deadbear.wartui.core.Tone as CoreTone
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** The tags the emulator test finds the Captures tab's nodes by. */
object CapturesTags {
    const val EMPTY = "captures_empty"
    const val JOB_LINE = "captures_job_line"
    const val EXPORT = "captures_export"
    const val EXPORTED = "captures_exported"
    const val SHARE = "captures_share"
    const val SHARE_SHEET = "captures_share_sheet"
    const val DELETE = "captures_delete"
    const val DELETE_SHEET = "captures_delete_sheet"

    /** [capture]'s row, the part a tap expands. */
    fun row(capture: String) = "captures_row_$capture"
}

/** What the Captures tab's taps call, each the ViewModel's action, or a tab to open. */
data class CapturesActions(
    val onToggle: (String) -> Unit,
    val onMap: (String) -> Unit,
    val onUpload: (String) -> Unit,
    val onExport: (String) -> Unit,
    val onShare: (String, ShareTo) -> Unit,
    val onShareExport: (String, ShareTo) -> Unit,
    val onDelete: (String) -> Unit,
    val onDeleteExport: (String) -> Unit,
    val onUploadAllNew: () -> Unit,
    val onAskBulkDelete: () -> Unit,
    val onBulkDelete: (BulkDelete) -> Unit,
    val onShareWhat: (ShareWhat) -> Unit,
    val onCloseAsking: () -> Unit,
    val onConfirmDelete: (ULong) -> Unit,
    val onCancelDelete: () -> Unit,
    val upload: UploadActions,
    val onDismissJob: () -> Unit,
    val onOpenScan: () -> Unit,
)

/**
 * The Captures tab, drawn from [state]: the list's buttons and the job's line over every capture,
 * newest first, one row expanded to its actions at a time, and a capture's own job in its row. It
 * holds no state: a sheet is up while [state] says so.
 */
@Composable
fun CapturesScreen(
    state: CapturesUiState,
    actions: CapturesActions,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.fillMaxSize()) {
        Column(
            modifier =
                Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            when (state) {
                CapturesUiState.Loading -> Frame {}
                is CapturesUiState.Loaded -> Loaded(state, actions)
            }
        }
        if (state is CapturesUiState.Loaded) {
            state.sheet?.let { Sheet(it, actions, Modifier.align(Alignment.BottomCenter)) }
        }
    }
}

@Composable
private fun Frame(content: @Composable ColumnScope.() -> Unit) {
    TitledBox(title = stringResource(R.string.captures_title), modifier = Modifier.fillMaxWidth()) {
        Column(content = content)
    }
}

@Composable
private fun Loaded(
    state: CapturesUiState.Loaded,
    actions: CapturesActions,
) {
    val listed = state.error == null && state.rows.isNotEmpty()
    if (listed) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            BlockButton(
                text = stringResource(R.string.captures_upload_all_new),
                onClick = actions.onUploadAllNew,
                modifier = Modifier.weight(1f),
            )
            BlockButton(
                text = stringResource(R.string.captures_delete_menu),
                onClick = actions.onAskBulkDelete,
                modifier = Modifier.width(IntrinsicSize.Max),
                destructive = true,
            )
        }
    }
    state.jobLine?.let { JobLineRow(it, actions.onDismissJob) }
    Frame {
        when {
            state.error != null -> {
                StatusLine(state.error, maxLines = Int.MAX_VALUE)
            }

            state.rows.isEmpty() -> {
                StatusLine(
                    text = stringResource(R.string.captures_empty),
                    tone = KitTone.Hint,
                    modifier = Modifier.testTag(CapturesTags.EMPTY),
                )
            }

            else -> {
                state.rows.forEachIndexed { index, row ->
                    if (index > 0) Rule()
                    CaptureRowView(row, actions)
                }
            }
        }
    }
    if (state.error == null && state.rows.isEmpty()) {
        BlockButton(text = stringResource(R.string.captures_open_scan), onClick = actions.onOpenScan)
    }
}

/** The job's line over the list, and CLOSE once it has ended. */
@Composable
private fun JobLineRow(
    line: JobLine,
    onClose: () -> Unit,
) {
    val worded =
        when (line) {
            is JobLine.Exporting -> Worded(stringResource(R.string.captures_exporting, line.name), KitTone.Hint, false)
            is JobLine.Preparing -> Worded(stringResource(R.string.captures_preparing, line.name), KitTone.Hint, false)
            is JobLine.Ended -> Worded(line.line.text, line.line.tone.toKit(), true)
            is JobLine.Told -> worded(line.handed)
        }
    ClosingLine(worded, onClose, Modifier.testTag(CapturesTags.JOB_LINE))
}

/** A save's or a share's line, which CLOSE puts away. */
@Composable
private fun worded(handed: Handed): Worded =
    when (handed) {
        is Handed.Saved -> Worded(pluralStringResource(R.plurals.captures_saved, handed.count, handed.count), KitTone.Ok, true)
        Handed.NotSaved -> Worded(stringResource(R.string.captures_not_saved), KitTone.Fault, true)
        Handed.NotShared -> Worded(stringResource(R.string.captures_not_shared), KitTone.Fault, true)
    }

/** A line, and CLOSE beside it when [worded] says it closes. */
@Composable
private fun ClosingLine(
    worded: Worded,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        StatusLine(
            text = worded.text,
            tone = worded.tone,
            modifier = modifier.weight(1f),
            maxLines = Int.MAX_VALUE,
        )
        if (worded.closes) {
            BlockButton(
                text = stringResource(R.string.captures_close),
                onClick = onClose,
                modifier = Modifier.width(IntrinsicSize.Max),
            )
        }
    }
}

private data class Worded(
    val text: String,
    val tone: KitTone,
    val closes: Boolean,
)

@Composable
private fun Rule() {
    Box(modifier = Modifier.fillMaxWidth().height(WartuiTheme.rule).background(WartuiTheme.colors.dim))
}

/** One capture: a tap on it expands it to its actions. */
@Composable
private fun CaptureRowView(
    row: CaptureRow,
    actions: CapturesActions,
) {
    val card = row.card
    Column(modifier = Modifier.padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Column(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .clickable(role = Role.Button) { actions.onToggle(card.capture) }
                    .testTag(CapturesTags.row(card.capture)),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                StatusLine(card.started, Modifier.weight(1f))
                val size =
                    if (card.exports.isEmpty()) {
                        card.size.text
                    } else {
                        stringResource(R.string.captures_size_exported, card.size.text)
                    }
                StatusLine(size, card.size.tone.toKit())
            }
            SiteLine(stringResource(R.string.captures_wdgwars), card.wdgwars)
            SiteLine(stringResource(R.string.captures_wigle), card.wigle)
            Marks(card)
        }
        row.job?.let { RowJobView(it, card, actions) }
        if (row.expanded) Actions(card, actions)
        row.lock?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    }
}

/** The capture's own job, under its site lines whether or not the row is expanded. */
@Composable
private fun RowJobView(
    job: RowJob,
    card: CaptureCard,
    actions: CapturesActions,
) {
    when (job) {
        RowJob.Exporting -> ClosingLine(Worded(stringResource(R.string.captures_row_exporting), KitTone.Hint, false), actions.onDismissJob)
        RowJob.Preparing -> ClosingLine(Worded(stringResource(R.string.captures_row_preparing), KitTone.Hint, false), actions.onDismissJob)
        is RowJob.Exported -> ExportedBlock(job.line, card, actions)
        is RowJob.Told -> ClosingLine(worded(job.handed), actions.onDismissJob)
    }
}

/**
 * An export that ended: what it made, its counts, and the CSV's share and save, which go straight
 * to the share sheet or the picker, the choice made.
 */
@Composable
private fun ExportedBlock(
    line: TextLine,
    card: CaptureCard,
    actions: CapturesActions,
) {
    val lock = card.can.shareExport
    val capture = card.capture
    Column(
        modifier = Modifier.fillMaxWidth().testTag(CapturesTags.EXPORTED),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        StatusLine(stringResource(R.string.captures_exported), KitTone.Ok, maxLines = Int.MAX_VALUE)
        StatusLine(line, maxLines = Int.MAX_VALUE)
        TwoActions(
            { Action(R.string.captures_share_csv, lock, it) { actions.onShareExport(capture, ShareTo.SHARE) } },
            { Action(R.string.captures_save_csv, lock, it) { actions.onShareExport(capture, ShareTo.SAVE) } },
        )
        BlockButton(text = stringResource(R.string.captures_close), onClick = actions.onDismissJob)
    }
}

/** A site's last upload, hidden when the model leaves it empty, as on an unreadable capture. */
@Composable
private fun SiteLine(
    site: String,
    line: TextLine,
) {
    if (line.text.isEmpty()) return
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        StatusLine(site, KitTone.Hint, Modifier.widthIn(min = 80.dp))
        StatusLine(line)
    }
}

/** What the card says it is: running, test data or unreadable. */
@Composable
private fun Marks(card: CaptureCard) {
    val marks =
        listOfNotNull(
            (R.string.captures_running to KitTone.Ok).takeIf { card.running },
            (R.string.captures_test_data to KitTone.Warning).takeIf { card.testData },
            (R.string.captures_unreadable to KitTone.Fault).takeIf { card.unreadable },
        )
    if (marks.isEmpty()) return
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        marks.forEach { (text, tone) -> StatusLine(stringResource(text), tone) }
    }
}

/** An expanded row's actions, two to a line so each label fits a narrow phone. */
@Composable
private fun Actions(
    card: CaptureCard,
    actions: CapturesActions,
) {
    val can = card.can
    val capture = card.capture
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        TwoActions(
            { Action(R.string.captures_map, can.map, it) { actions.onMap(capture) } },
            { Action(R.string.captures_upload, can.upload, it) { actions.onUpload(capture) } },
        )
        TwoActions(
            { Action(R.string.captures_export, can.export, it.testTag(CapturesTags.EXPORT)) { actions.onExport(capture) } },
            { Action(R.string.captures_share, null, it.testTag(CapturesTags.SHARE)) { actions.onShare(capture, ShareTo.SHARE) } },
        )
        TwoActions(
            { Action(R.string.captures_save_to, null, it) { actions.onShare(capture, ShareTo.SAVE) } },
            {
                Action(R.string.captures_delete, can.delete, it.testTag(CapturesTags.DELETE), destructive = true) {
                    actions.onDelete(capture)
                }
            },
        )
        Action(R.string.captures_delete_export, can.deleteExport, Modifier, destructive = true) { actions.onDeleteExport(capture) }
    }
}

@Composable
private fun TwoActions(
    first: @Composable (Modifier) -> Unit,
    second: @Composable (Modifier) -> Unit,
) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        first(Modifier.weight(1f))
        second(Modifier.weight(1f))
    }
}

/** An action, dim while [lock] holds a reason; a tap on it then shows the reason. */
@Composable
private fun Action(
    text: Int,
    lock: TextLine?,
    modifier: Modifier,
    destructive: Boolean = false,
    onClick: () -> Unit,
) {
    BlockButton(
        text = stringResource(text),
        onClick = onClick,
        modifier = modifier,
        destructive = destructive,
        locked = lock != null,
    )
}

/**
 * The sheet [sheet] names. [placement] is where a preview draws its body in place; a real sheet
 * opens in its own window and takes none of the screen's layout.
 */
@Composable
private fun Sheet(
    sheet: CapturesSheet,
    actions: CapturesActions,
    placement: Modifier,
) {
    when (sheet) {
        is CapturesSheet.Delete -> {
            DeleteSheet(sheet, actions, placement)
        }

        is CapturesSheet.ShareWhat -> {
            SheetFrame(onDismiss = actions.onCloseAsking, placement = placement, tag = CapturesTags.SHARE_SHEET) {
                ShareWhatBody(sheet, actions)
            }
        }

        CapturesSheet.BulkDelete -> {
            SheetFrame(onDismiss = actions.onCloseAsking, placement = placement) { BulkDeleteBody(actions) }
        }

        is CapturesSheet.Upload -> {
            UploadSheet(sheet.stage, actions.upload, placement)
        }
    }
}

/** The model's delete confirm, answered with the ticket it was drawn with. */
@Composable
private fun DeleteSheet(
    sheet: CapturesSheet.Delete,
    actions: CapturesActions,
    placement: Modifier,
) {
    val yes = stringResource(R.string.captures_delete)
    val no = stringResource(R.string.captures_cancel)
    val onYes = { actions.onConfirmDelete(sheet.ticket) }
    if (LocalInspectionMode.current) {
        ConfirmSheetContent(
            line = sheet.line.text,
            yes = yes,
            no = no,
            destructive = true,
            onYes = onYes,
            onNo = actions.onCancelDelete,
            modifier = placement,
        )
    } else {
        ConfirmSheet(
            line = sheet.line.text,
            onYes = onYes,
            onNo = actions.onCancelDelete,
            modifier = Modifier.testTag(CapturesTags.DELETE_SHEET),
            yes = yes,
            no = no,
            destructive = true,
        )
    }
}

@Composable
private fun ColumnScope.ShareWhatBody(
    sheet: CapturesSheet.ShareWhat,
    actions: CapturesActions,
) {
    val line =
        when (sheet.to) {
            ShareTo.SHARE -> R.string.captures_share_what
            ShareTo.SAVE -> R.string.captures_save_what
        }
    Text(text = stringResource(line), color = WartuiTheme.colors.text, style = WartuiTheme.type.body)
    BlockButton(
        text = stringResource(R.string.captures_database),
        onClick = { actions.onShareWhat(ShareWhat.DATABASE) },
        locked = sheet.databaseLock != null,
    )
    BlockButton(
        text = stringResource(R.string.captures_wigle_csv),
        onClick = { actions.onShareWhat(ShareWhat.EXPORT) },
        locked = sheet.exportLock != null,
    )
    sheet.shown?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    BlockButton(text = stringResource(R.string.captures_cancel), onClick = actions.onCloseAsking)
}

@Composable
private fun ColumnScope.BulkDeleteBody(actions: CapturesActions) {
    Text(
        text = stringResource(R.string.captures_bulk_delete_line),
        color = WartuiTheme.colors.text,
        style = WartuiTheme.type.body,
    )
    BlockButton(
        text = stringResource(R.string.captures_delete_all_exports),
        onClick = { actions.onBulkDelete(BulkDelete.AllExports) },
        destructive = true,
    )
    BlockButton(
        text = stringResource(R.string.captures_delete_everything),
        onClick = { actions.onBulkDelete(BulkDelete.Everything) },
        destructive = true,
    )
    BlockButton(text = stringResource(R.string.captures_cancel), onClick = actions.onCloseAsking)
}

/**
 * A sheet of this tab's, tagged [tag] for the emulator test, or in a preview, which has no window
 * for one, its body where [placement] puts it. The real sheet takes no [placement]: on the sheet's
 * surface, inside its own window, a parent's alignment pushes it off the screen.
 */
@Composable
internal fun SheetFrame(
    onDismiss: () -> Unit,
    placement: Modifier,
    tag: String? = null,
    dismissable: Boolean = true,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (LocalInspectionMode.current) {
        WartuiSheetContent(modifier = placement, content = content)
    } else {
        val tagged = if (tag != null) Modifier.testTag(tag) else Modifier
        WartuiSheet(onDismiss = onDismiss, modifier = tagged, dismissable = dismissable, content = content)
    }
}

// Previews: from sample states. The text is sample data, not the app's wording.

internal fun previewLine(
    text: String,
    tone: CoreTone = CoreTone.TEXT,
) = TextLine(text, tone)

private val Open = Allowed(null, null, null, null, null, null, null)

private fun sampleCard(
    capture: String,
    started: String,
    size: String,
    wdgwars: String = "never",
    wigle: String = "never",
    exports: List<String> = emptyList(),
    running: Boolean = false,
    testData: Boolean = false,
    unreadable: Boolean = false,
    can: Allowed = Open.copy(deleteExport = if (exports.isEmpty()) previewLine("no export", CoreTone.HINT) else null),
) = CaptureCard(
    capture = capture,
    started = previewLine(started),
    size = previewLine(size, CoreTone.HINT),
    running = running,
    testData = testData,
    unreadable = unreadable,
    wdgwars = previewLine(wdgwars, CoreTone.HINT),
    wigle = previewLine(wigle, CoreTone.HINT),
    exports = exports,
    can = can,
)

private val RunningCard =
    sampleCard(
        "wartui-2026-12-07-180211.db",
        "2026-12-07 18:02",
        "3 MB",
        running = true,
        can =
            Open.copy(
                upload = previewLine("capture running", CoreTone.HINT),
                shareDatabase = previewLine("capture running", CoreTone.HINT),
                delete = previewLine("capture running", CoreTone.HINT),
                deleteExport = previewLine("no export", CoreTone.HINT),
            ),
    )

private val SentCard =
    sampleCard(
        "wartui-2026-12-06-091400.db",
        "2026-12-06 09:14",
        "41 MB",
        wdgwars = "sent 2026-12-06",
        wigle = "no key",
        exports = listOf("wartui-2026-12-06-091400.csv.gz"),
        can = Open.copy(export = previewLine("already exported", CoreTone.HINT)),
    )

private val TestCard =
    sampleCard(
        "wartui-2026-12-01-204000.db",
        "2026-12-01 20:40",
        "12 MB",
        testData = true,
        exports = listOf("wartui-2026-12-01-204000.csv.gz"),
        can =
            Open.copy(
                upload = previewLine("test data is never uploaded", CoreTone.HINT),
                export = previewLine("already exported", CoreTone.HINT),
            ),
    )

private val UnreadableCard =
    sampleCard(
        "wartui-2026-11-20-110500.db",
        "2026-11-20 11:05",
        "880 kB",
        wdgwars = "",
        wigle = "",
        unreadable = true,
        can =
            Open.copy(
                map = previewLine("unreadable", CoreTone.HINT),
                upload = previewLine("unreadable", CoreTone.HINT),
                export = previewLine("unreadable", CoreTone.HINT),
                shareExport = previewLine("unreadable", CoreTone.HINT),
                deleteExport = previewLine("unreadable", CoreTone.HINT),
            ),
    )

private fun rows(
    vararg cards: CaptureCard,
    expanded: String? = null,
    lock: TextLine? = null,
    job: Pair<String, RowJob>? = null,
) = cards.map { card ->
    CaptureRow(
        card,
        expanded = card.capture == expanded,
        lock = lock?.takeIf { card.capture == expanded },
        job = job?.takeIf { it.first == card.capture }?.second,
    )
}

internal val SampleList =
    CapturesUiState.Loaded(
        error = null,
        rows = rows(RunningCard, SentCard, TestCard),
        jobLine = null,
        sheet = null,
    )

internal val NoCapturesActions =
    CapturesActions(
        onToggle = {},
        onMap = {},
        onUpload = {},
        onExport = {},
        onShare = { _, _ -> },
        onShareExport = { _, _ -> },
        onDelete = {},
        onDeleteExport = {},
        onUploadAllNew = {},
        onAskBulkDelete = {},
        onBulkDelete = {},
        onShareWhat = {},
        onCloseAsking = {},
        onConfirmDelete = {},
        onCancelDelete = {},
        upload = NoUploadActions,
        onDismissJob = {},
        onOpenScan = {},
    )

/** The tab as a phone of the preview's width shows it: the screen pads itself, so no frame adds more. */
@Composable
internal fun CapturesPreview(state: CapturesUiState) {
    WartuiTheme {
        CapturesScreen(
            state = state,
            actions = NoCapturesActions,
            modifier = Modifier.background(WartuiTheme.colors.ground),
        )
    }
}

@Preview(widthDp = 360, heightDp = 1000)
@Composable
private fun CapturesListPreview() {
    CapturesPreview(
        SampleList.copy(
            rows =
                rows(
                    RunningCard,
                    SentCard,
                    TestCard,
                    job = SentCard.capture to RowJob.Exported(previewLine("48,211 sightings 31,002 deduped in 1 file")),
                ),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 1000)
@Composable
private fun CapturesExpandedLockedPreview() {
    CapturesPreview(
        SampleList.copy(
            rows =
                rows(
                    RunningCard,
                    SentCard,
                    TestCard,
                    expanded = TestCard.capture,
                    lock = TestCard.can.upload,
                    job = TestCard.capture to RowJob.Told(Handed.Saved(1)),
                ),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 1000)
@Composable
private fun CapturesRunningPreview() {
    CapturesPreview(
        SampleList.copy(
            rows =
                rows(
                    RunningCard,
                    SentCard,
                    expanded = RunningCard.capture,
                    lock = RunningCard.can.delete,
                    job = RunningCard.capture to RowJob.Exporting,
                ),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 1000)
@Composable
private fun CapturesTestDataPreview() {
    CapturesPreview(
        SampleList.copy(rows = rows(TestCard, expanded = TestCard.capture, job = TestCard.capture to RowJob.Told(Handed.NotShared))),
    )
}

@Preview(widthDp = 360, heightDp = 1000)
@Composable
private fun CapturesUnreadablePreview() {
    CapturesPreview(
        SampleList.copy(
            rows = rows(UnreadableCard, expanded = UnreadableCard.capture, lock = UnreadableCard.can.map),
            jobLine = JobLine.Told(Handed.NotSaved),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun CapturesEmptyPreview() {
    CapturesPreview(SampleList.copy(rows = emptyList(), jobLine = JobLine.Ended(previewLine("deleted 1 capture and 1 export"))))
}

@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun CapturesLoadingPreview() {
    CapturesPreview(CapturesUiState.Loading)
}

@Preview(widthDp = 360, heightDp = 640)
@Composable
private fun CapturesErrorPreview() {
    CapturesPreview(
        SampleList.copy(rows = emptyList(), error = previewLine("the captures could not be read", CoreTone.FAULT)),
    )
}

@Preview(widthDp = 360, heightDp = 900)
@Composable
private fun CapturesDeleteSheetPreview() {
    CapturesPreview(
        SampleList.copy(sheet = CapturesSheet.Delete(7UL, previewLine("delete the 2026-12-06 09:14 capture and its export?"))),
    )
}

@Preview(widthDp = 360, heightDp = 1000)
@Composable
private fun CapturesShareWhatPreview() {
    CapturesPreview(
        SampleList.copy(
            sheet =
                CapturesSheet.ShareWhat(
                    capture = RunningCard.capture,
                    to = ShareTo.SAVE,
                    databaseLock = RunningCard.can.shareDatabase,
                    exportLock = null,
                    shown = RunningCard.can.shareDatabase,
                ),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 1000)
@Composable
private fun CapturesBulkDeletePreview() {
    CapturesPreview(SampleList.copy(sheet = CapturesSheet.BulkDelete))
}
