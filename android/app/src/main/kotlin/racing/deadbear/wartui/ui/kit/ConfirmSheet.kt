package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A bottom sheet that asks once: a [line], a yes and a no. A [destructive] yes is drawn in the
 * fault color. Swiping it away or tapping outside it answers no.
 *
 * The caller shows it by composing it and hides it by not, so whether it is up is the caller's
 * state.
 */
@OptIn(ExperimentalMaterial3Api::class)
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
    ModalBottomSheet(
        onDismissRequest = onNo,
        modifier = modifier,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        shape = WartuiTheme.shape,
        containerColor = WartuiTheme.colors.raised,
        contentColor = WartuiTheme.colors.text,
        dragHandle = null,
    ) {
        ConfirmSheetContent(
            line = line,
            yes = yes,
            no = no,
            destructive = destructive,
            onYes = onYes,
            onNo = onNo,
            modifier = Modifier.navigationBarsPadding(),
        )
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
    val colors = WartuiTheme.colors
    Column(modifier = modifier.fillMaxWidth().background(colors.raised)) {
        Box(modifier = Modifier.fillMaxWidth().height(WartuiTheme.rule).background(colors.dim))
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(text = line, color = colors.text, style = WartuiTheme.type.body)
            BlockButton(text = yes, onClick = onYes, destructive = destructive)
            BlockButton(text = no, onClick = onNo)
        }
    }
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
