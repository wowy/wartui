package racing.deadbear.wartui.ui.settings

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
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

/**
 * The excluded SSIDs page: the list as staged, each with REMOVE, and a field to add one. The app
 * core checks an SSID as it is added, and [refusal] says why it took none.
 *
 * The field keeps its text after ADD until [excluded] holds the SSID, so a refused SSID stays
 * there to fix. [onRemove] takes the row's SSID with its index, so a tap on a row that has moved
 * removes nothing.
 */
@Composable
fun ExcludedPage(
    excluded: List<String>,
    refusal: TextLine?,
    onAdd: (String) -> Unit,
    onRemove: (Int, String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var text by rememberSaveable { mutableStateOf("") }
    var sent by remember { mutableStateOf<AddSent?>(null) }
    LaunchedEffect(excluded, sent) {
        val add = sent ?: return@LaunchedEffect
        if (addLanded(add.before, excluded, add.ssid)) {
            text = ""
            sent = null
        }
    }
    SettingsPage(title = stringResource(R.string.excluded_title), onBack = onBack, modifier = modifier) {
        if (excluded.isEmpty()) {
            Text(text = stringResource(R.string.excluded_empty), color = WartuiTheme.colors.hint, style = WartuiTheme.type.body)
        }
        excluded.forEachIndexed { index, ssid -> SsidRow(ssid, onRemove = { onRemove(index, ssid) }) }
        Column(modifier = Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            EntryField(
                value = text,
                onValueChange = { text = it },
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
                    sent = AddSent(before = excluded, ssid = text)
                    onAdd(text)
                },
                enabled = text.isNotEmpty(),
            )
        }
        Text(text = stringResource(R.string.excluded_line), color = WartuiTheme.colors.hint, style = WartuiTheme.type.small)
    }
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

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ExcludedRefusedPreview() {
    PreviewFrame {
        ExcludedPage(
            excluded = listOf("Example Home", "Example Office", "Example Hotspot"),
            refusal = previewLine("already listed", CoreTone.WARNING),
            onAdd = {},
            onRemove = { _, _ -> },
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ExcludedEmptyPreview() {
    PreviewFrame {
        ExcludedPage(excluded = emptyList(), refusal = null, onAdd = {}, onRemove = { _, _ -> }, onBack = {})
    }
}
