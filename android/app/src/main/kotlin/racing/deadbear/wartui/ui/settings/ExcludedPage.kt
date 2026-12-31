package racing.deadbear.wartui.ui.settings

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.retain.retain
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.core.Tone as CoreTone

/** What the excluded SSIDs page's taps call, each the ViewModel's action. */
data class ExcludedActions(
    val onAdd: (String) -> Unit,
    val onRemove: (String) -> Unit,
    val onStartNew: () -> Unit,
    val onConfirmNew: () -> Unit,
    val onCancelNew: () -> Unit,
)

/**
 * The excluded SSIDs page: the saved list, each with REMOVE, and a field to add one. The app core
 * saves the list at each ADD and REMOVE, checks an SSID as it is added, and [refusal] says why it
 * took none.
 *
 * While [lock] says the saved list cannot be read, START NEW LIST is all the page offers. It asks
 * first, while [newConfirm] says what a new list gives up.
 *
 * The field keeps its text after ADD until [excluded] holds the SSID, so a refused SSID stays
 * there to fix. It clears then only if it still holds the SSID sent, so what was typed after ADD
 * stays. The ADD waiting on its answer is held with `retain`, in memory only, so it survives the
 * phone turning and the field still clears once the list holds the SSID. REMOVE sends the row's
 * SSID, which the core removes by name.
 */
@Composable
fun ExcludedPage(
    excluded: List<String>,
    refusal: TextLine?,
    lock: TextLine?,
    newConfirm: TextLine?,
    actions: ExcludedActions,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.fillMaxSize()) {
        SettingsPage(title = stringResource(R.string.excluded_title), onBack = onBack) {
            if (lock == null) Listed(excluded, refusal, actions) else Unread(lock, actions.onStartNew)
        }
        newConfirm?.let { line ->
            DestructiveConfirm(
                line = stringResource(R.string.excluded_start_new_confirm),
                onYes = actions.onConfirmNew,
                onNo = actions.onCancelNew,
                modifier = Modifier.align(Alignment.BottomCenter),
            ) {
                StatusLine(line, maxLines = Int.MAX_VALUE)
            }
        }
    }
}

/** The saved list, and the field that adds to it. */
@Composable
private fun Listed(
    excluded: List<String>,
    refusal: TextLine?,
    actions: ExcludedActions,
) {
    val field = rememberTextFieldState()
    var sent by retain { mutableStateOf<AddSent?>(null) }
    LaunchedEffect(excluded, sent) {
        val add = sent ?: return@LaunchedEffect
        if (addLanded(add.before, excluded, add.ssid)) {
            if (field.text.contentEquals(add.ssid)) field.clearText()
            sent = null
        }
    }
    if (excluded.isEmpty()) {
        Text(text = stringResource(R.string.excluded_empty), color = WartuiTheme.colors.hint, style = WartuiTheme.type.body)
    }
    excluded.forEach { ssid -> SsidRow(ssid, onRemove = { actions.onRemove(ssid) }) }
    Column(modifier = Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        EntryField(
            state = field,
            hint = stringResource(R.string.excluded_hint),
            keyboardOptions =
                KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    imeAction = ImeAction.Done,
                ),
        )
        refusal?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
        BlockButton(
            text = stringResource(R.string.excluded_add),
            onClick = {
                val ssid = field.text.toString()
                sent = AddSent(before = excluded, ssid = ssid)
                actions.onAdd(ssid)
            },
            enabled = field.text.isNotEmpty(),
        )
    }
    Text(text = stringResource(R.string.excluded_line), color = WartuiTheme.colors.hint, style = WartuiTheme.type.small)
}

/** In place of a list that cannot be read: why nothing changes it, and the way to a new one. */
@Composable
private fun Unread(
    lock: TextLine,
    onStartNew: () -> Unit,
) {
    Column(modifier = Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        StatusLine(lock, maxLines = Int.MAX_VALUE)
        BlockButton(text = stringResource(R.string.excluded_start_new), onClick = onStartNew, destructive = true)
    }
    Text(
        text = stringResource(R.string.excluded_start_new_note),
        color = WartuiTheme.colors.hint,
        style = WartuiTheme.type.small,
    )
}

/** An ADD the page sent: [ssid], against the list as it stood then. */
private data class AddSent(
    val before: List<String>,
    val ssid: String,
)

/**
 * Whether [after] holds [added] once more than [before] did. The app core adds an SSID as typed,
 * untrimmed, and refuses one already listed, so a refusal leaves the count as it was.
 */
internal fun addLanded(
    before: List<String>,
    after: List<String>,
    added: String,
): Boolean = after.count { it == added } > before.count { it == added }

@Composable
private fun SsidRow(
    ssid: String,
    onRemove: () -> Unit,
) {
    val colors = WartuiTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            text = ssid,
            modifier = Modifier.weight(1f),
            color = colors.text,
            style = WartuiTheme.type.body,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        val description = stringResource(R.string.excluded_remove_description, ssid)
        Box(
            modifier =
                Modifier
                    .heightIn(min = 48.dp)
                    .border(WartuiTheme.rule, colors.text, WartuiTheme.shape)
                    .clickable(onClick = onRemove)
                    .clearAndSetSemantics {
                        contentDescription = description
                        role = Role.Button
                    }.padding(horizontal = 12.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(text = stringResource(R.string.excluded_remove), color = colors.text, style = WartuiTheme.type.body)
        }
    }
}

internal val NoExcludedActions =
    ExcludedActions(onAdd = {}, onRemove = {}, onStartNew = {}, onConfirmNew = {}, onCancelNew = {})

/** The core's line while the saved list cannot be read, for this page's previews and the tab's. */
internal val SampleExcludedLock =
    previewLine("the excluded ssids could not be read: start a new list to change them", CoreTone.WARNING)

@Composable
private fun ExcludedPreview(
    excluded: List<String> = emptyList(),
    refusal: TextLine? = null,
    lock: TextLine? = null,
    newConfirm: TextLine? = null,
) {
    PreviewFrame {
        ExcludedPage(
            excluded = excluded,
            refusal = refusal,
            lock = lock,
            newConfirm = newConfirm,
            actions = NoExcludedActions,
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ExcludedRefusedPreview() {
    ExcludedPreview(
        excluded = listOf("Example Home", "Example Office", "Example Hotspot"),
        refusal = previewLine("already listed", CoreTone.WARNING),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ExcludedEmptyPreview() {
    ExcludedPreview()
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ExcludedUnreadPreview() {
    ExcludedPreview(lock = SampleExcludedLock)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ExcludedNewListConfirmPreview() {
    ExcludedPreview(
        lock = SampleExcludedLock,
        newConfirm =
            previewLine("the networks you excluded before will be recorded until you add them again", CoreTone.WARNING),
    )
}
