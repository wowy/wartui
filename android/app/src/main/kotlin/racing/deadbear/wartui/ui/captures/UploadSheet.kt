package racing.deadbear.wartui.ui.captures

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.SiteProgress
import racing.deadbear.wartui.core.SiteSummary
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.core.Tone as CoreTone
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** What the upload sheet's buttons call. */
data class UploadActions(
    /** UPLOAD: the operator's yes to the confirm drawn with the ticket. */
    val onConfirm: (ULong) -> Unit,
    val onCancel: () -> Unit,
    val onStop: () -> Unit,
    val onClose: () -> Unit,
    val onOpenSettings: () -> Unit,
)

/**
 * The upload, one sheet over the model's stages. UPLOAD is the only button that sends the yes,
 * with the ticket the confirm was drawn with. While data is still going, the sheet cannot be put
 * away: STOP is the way to end it. Once every site has its data, closing it stops nothing, so it
 * closes as an ended job does and the upload's result comes as a notice. [placement] places the
 * body in a preview alone, as [SheetFrame]'s does.
 */
@Composable
internal fun UploadSheet(
    stage: UploadStage,
    actions: UploadActions,
    placement: Modifier,
) {
    val onDismiss =
        when (stage) {
            is UploadStage.UploadPreparing, is UploadStage.UploadConfirm -> actions.onCancel
            is UploadStage.UploadRefused, is UploadStage.Uploaded -> actions.onClose
            is UploadStage.Uploading -> if (stage.sent) actions.onClose else ({})
        }
    val dismissable = stage !is UploadStage.Uploading || stage.sent
    SheetFrame(onDismiss = onDismiss, placement = placement, dismissable = dismissable) {
        when (stage) {
            is UploadStage.UploadPreparing -> Preparing(stage, actions)
            is UploadStage.UploadConfirm -> Confirm(stage, actions)
            is UploadStage.UploadRefused -> Refused(stage, actions)
            is UploadStage.Uploading -> Sending(stage, actions)
            is UploadStage.Uploaded -> Done(stage, actions)
        }
    }
}

@Composable
private fun Preparing(
    stage: UploadStage.UploadPreparing,
    actions: UploadActions,
) {
    StatusLine(
        text = pluralStringResource(R.plurals.captures_upload_preparing, stage.captures, stage.captures),
        tone = KitTone.Hint,
        maxLines = Int.MAX_VALUE,
    )
    BlockButton(text = stringResource(R.string.captures_cancel), onClick = actions.onCancel)
}

@Composable
private fun Confirm(
    stage: UploadStage.UploadConfirm,
    actions: UploadActions,
) {
    stage.sites.forEachIndexed { index, site ->
        Heading(site.capture, stage.sites.getOrNull(index - 1)?.capture)
        SiteBlock(site)
    }
    stage.notes.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
    BlockButton(text = stringResource(R.string.captures_upload), onClick = { actions.onConfirm(stage.ticket) })
    BlockButton(text = stringResource(R.string.captures_cancel), onClick = actions.onCancel)
}

@Composable
private fun Refused(
    stage: UploadStage.UploadRefused,
    actions: UploadActions,
) {
    stage.lines.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
    if (stage.needsKeys) {
        BlockButton(text = stringResource(R.string.captures_open_settings), onClick = actions.onOpenSettings)
    }
    BlockButton(text = stringResource(R.string.captures_close), onClick = actions.onClose)
}

@Composable
private fun Sending(
    stage: UploadStage.Uploading,
    actions: UploadActions,
) {
    stage.progress.forEachIndexed { index, site ->
        Heading(site.capture, stage.progress.getOrNull(index - 1)?.capture)
        SiteProgressLine(site)
    }
    if (stage.sent) {
        StatusLine(text = stringResource(R.string.captures_upload_sent), tone = KitTone.Hint, maxLines = Int.MAX_VALUE)
        BlockButton(text = stringResource(R.string.captures_close), onClick = actions.onClose)
    } else {
        BlockButton(text = stringResource(R.string.captures_stop), onClick = actions.onStop)
    }
}

@Composable
private fun Done(
    stage: UploadStage.Uploaded,
    actions: UploadActions,
) {
    stage.outcome.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
    BlockButton(text = stringResource(R.string.captures_close), onClick = actions.onClose)
}

/** A capture's date over its sites, once for a run of them; none for a single capture. */
@Composable
private fun Heading(
    capture: TextLine?,
    before: TextLine?,
) {
    if (capture != null && capture != before) StatusLine(capture)
}

/** A site on the confirm: its name, dim when it does not go on the yes, and its lines. */
@Composable
private fun SiteBlock(site: SiteSummary) {
    Column {
        Text(
            text = site.site.text,
            color = if (site.ready) WartuiTheme.colors.text else WartuiTheme.colors.dim,
            style = WartuiTheme.type.body,
        )
        site.lines.forEach { StatusLine(it, Modifier.padding(start = 16.dp), maxLines = Int.MAX_VALUE) }
    }
}

@Composable
private fun SiteProgressLine(site: SiteProgress) {
    Column {
        StatusLine(site.site)
        StatusLine(site.line, Modifier.padding(start = 16.dp), maxLines = Int.MAX_VALUE)
    }
}

// Previews: one per stage, from sample states. The text is sample data, not the app's wording.

internal val NoUploadActions =
    UploadActions(onConfirm = {}, onCancel = {}, onStop = {}, onClose = {}, onOpenSettings = {})

private fun uploadPreview(stage: UploadStage) = SampleList.copy(sheet = CapturesSheet.Upload(stage))

private val Dec06 = previewLine("2026-12-06 09:14")
private val Dec07 = previewLine("2026-12-07 18:02")

@Preview(widthDp = 360, heightDp = 800)
@Composable
private fun UploadPreparingPreview() {
    CapturesPreview(uploadPreview(UploadStage.UploadPreparing(3)))
}

@Preview(widthDp = 360, heightDp = 1100)
@Composable
private fun UploadConfirmAllNewPreview() {
    CapturesPreview(
        uploadPreview(
            UploadStage.UploadConfirm(
                ticket = 4UL,
                sites =
                    listOf(
                        SiteSummary(Dec06, previewLine("WDGWars"), listOf(previewLine("1,204 new rows"), sent("never")), true),
                        SiteSummary(Dec06, previewLine("WiGLE"), listOf(previewLine("1,204 new rows"), sent("never")), true),
                        SiteSummary(
                            Dec07,
                            previewLine("WDGWars"),
                            listOf(previewLine("nothing new since 2026-12-07", CoreTone.WARNING)),
                            false,
                        ),
                    ),
                notes =
                    listOf(
                        previewLine("1 test capture left off", CoreTone.WARNING),
                        previewLine("WiGLE: no key, set it in Settings", CoreTone.WARNING),
                    ),
            ),
        ),
    )
}

private fun sent(text: String) = previewLine("last sent $text", CoreTone.HINT)

@Preview(widthDp = 360, heightDp = 800)
@Composable
private fun UploadRefusedPreview() {
    CapturesPreview(
        uploadPreview(
            UploadStage.UploadRefused(
                lines = listOf(previewLine("no API key: set one in Settings", CoreTone.WARNING)),
                needsKeys = true,
            ),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 900)
@Composable
private fun UploadingPreview() {
    CapturesPreview(
        uploadPreview(
            UploadStage.Uploading(
                listOf(
                    SiteProgress(Dec06, previewLine("WDGWars"), previewLine("sent, job 4821 processing", CoreTone.OK)),
                    SiteProgress(Dec06, previewLine("WiGLE"), previewLine("sending part 1 of 2")),
                    SiteProgress(Dec07, previewLine("WDGWars"), previewLine("waiting", CoreTone.HINT)),
                ),
                sent = false,
            ),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 900)
@Composable
private fun UploadSentPreview() {
    CapturesPreview(
        uploadPreview(
            UploadStage.Uploading(
                listOf(
                    SiteProgress(Dec06, previewLine("WDGWars"), previewLine("sent, job 4821 processing", CoreTone.OK)),
                    SiteProgress(Dec06, previewLine("WiGLE"), previewLine("sent, transaction 20261206-00123", CoreTone.OK)),
                    SiteProgress(Dec07, previewLine("WDGWars"), previewLine("sent, job 4822 queued", CoreTone.OK)),
                ),
                sent = true,
            ),
        ),
    )
}

@Preview(widthDp = 360, heightDp = 800)
@Composable
private fun UploadedPreview() {
    CapturesPreview(
        uploadPreview(
            UploadStage.Uploaded(
                listOf(
                    previewLine("WDGWars: 1,204 rows taken, job 4821", CoreTone.OK),
                    previewLine("WiGLE: transaction 20261206-00123 queued", CoreTone.OK),
                ),
            ),
        ),
    )
}
