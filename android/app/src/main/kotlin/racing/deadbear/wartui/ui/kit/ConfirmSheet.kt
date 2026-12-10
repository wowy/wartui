package racing.deadbear.wartui.ui.kit

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A bottom sheet that asks once: a [line], a yes and a no. A [destructive] yes is drawn in the
 * fault color. Swiping it away or tapping outside it answers no.
 *
 * The caller shows it by composing it and hides it by not, so whether it is up is the caller's
 * state.
 */
@Composable
fun ConfirmSheet(
    line: String,
    onYes: () -> Unit,
    onNo: () -> Unit,
    modifier: Modifier = Modifier,
    yes: String = stringResource(R.string.confirm_yes),
    no: String = stringResource(R.string.confirm_no),
    destructive: Boolean = false,
) {
    WartuiSheet(onDismiss = onNo, modifier = modifier) {
        ConfirmBody(line = line, yes = yes, no = no, destructive = destructive, onYes = onYes, onNo = onNo)
    }
}

/** The sheet's body, apart from the sheet, which a preview cannot draw outside a window. */
@Composable
internal fun ConfirmSheetContent(
    line: String,
    yes: String,
    no: String,
    destructive: Boolean,
    onYes: () -> Unit,
    onNo: () -> Unit,
    modifier: Modifier = Modifier,
) {
    WartuiSheetContent(modifier = modifier) {
        ConfirmBody(line = line, yes = yes, no = no, destructive = destructive, onYes = onYes, onNo = onNo)
    }
}

@Composable
private fun ConfirmBody(
    line: String,
    yes: String,
    no: String,
    destructive: Boolean,
    onYes: () -> Unit,
    onNo: () -> Unit,
) {
    Text(text = line, color = WartuiTheme.colors.text, style = WartuiTheme.type.body)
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
