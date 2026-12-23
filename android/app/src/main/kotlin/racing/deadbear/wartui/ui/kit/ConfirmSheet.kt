package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A bottom sheet that asks once: a [line], a yes and a no. An [AnnotatedString] line keeps its
 * emphasis, and any other is plain. A [destructive] yes is drawn in the fault color. Swiping it
 * away, back or tapping outside it answers no, unless the caller passes [onDismiss] for a sheet
 * where leaving it is not an answer. [detail] draws under the line, for what the yes would do: the
 * kit knows no screen's model, so the screen fills it.
 *
 * The caller shows it by composing it and hides it by not, so whether it is up is the caller's
 * state.
 */
@Composable
fun ConfirmSheet(
    line: CharSequence,
    onYes: () -> Unit,
    onNo: () -> Unit,
    modifier: Modifier = Modifier,
    yes: String = stringResource(R.string.confirm_yes),
    no: String = stringResource(R.string.confirm_no),
    destructive: Boolean = false,
    onDismiss: () -> Unit = onNo,
    detail: @Composable ColumnScope.() -> Unit = {},
) {
    WartuiSheet(onDismiss = onDismiss, modifier = modifier) {
        ConfirmBody(line = line, yes = yes, no = no, destructive = destructive, onYes = onYes, onNo = onNo, detail = detail)
    }
}

/** The sheet's body, apart from the sheet, which a preview cannot draw outside a window. */
@Composable
internal fun ConfirmSheetContent(
    line: CharSequence,
    yes: String,
    no: String,
    destructive: Boolean,
    onYes: () -> Unit,
    onNo: () -> Unit,
    modifier: Modifier = Modifier,
    detail: @Composable ColumnScope.() -> Unit = {},
) {
    WartuiSheetContent(modifier = modifier) {
        ConfirmBody(line = line, yes = yes, no = no, destructive = destructive, onYes = onYes, onNo = onNo, detail = detail)
    }
}

@Composable
private fun ConfirmBody(
    line: CharSequence,
    yes: String,
    no: String,
    destructive: Boolean,
    onYes: () -> Unit,
    onNo: () -> Unit,
    detail: @Composable ColumnScope.() -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = line as? AnnotatedString ?: AnnotatedString(line.toString()),
            color = WartuiTheme.colors.text,
            style = WartuiTheme.type.body,
        )
        detail()
    }
    BlockButton(text = yes, onClick = onYes, destructive = destructive)
    BlockButton(text = no, onClick = onNo)
}

@Preview(widthDp = 360)
@Composable
private fun ConfirmSheetPreview() {
    PreviewFrame {
        ConfirmSheetContent(
            line = "Format the SD card? Its captures are lost.",
            yes = stringResource(R.string.confirm_yes),
            no = stringResource(R.string.confirm_no),
            destructive = true,
            onYes = {},
            onNo = {},
        )
    }
}

@Preview(widthDp = 360)
@Composable
private fun ConfirmSheetDetailPreview() {
    PreviewFrame {
        ConfirmSheetContent(
            line = "Update to this app's firmware?",
            yes = stringResource(R.string.confirm_yes),
            no = stringResource(R.string.confirm_no),
            destructive = false,
            onYes = {},
            onNo = {},
        ) {
            Column {
                StatusLine("device 0.6.0 -> 0.7.0", Tone.Text)
                StatusLine("13 nodes 0.1.0 -> 0.2.0", Tone.Text)
            }
            StatusLine("the device restarts into its new firmware first", Tone.Warning, maxLines = Int.MAX_VALUE)
        }
    }
}
