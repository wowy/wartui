package racing.deadbear.wartui.ui.settings

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * Why Android's Wi-Fi scan throttling costs a capture, and the way to turn it off: Developer
 * options, or About phone while they are hidden. It shows only as the operator turns `phone Wi-Fi`
 * on, so it offers no NO THANKS, and swiping it away answers nothing: either way it closes and the
 * switch stays on.
 *
 * A preview has no window for a sheet, so it draws the sheet's body where [modifier] places it.
 */
@Composable
internal fun ThrottleSheet(
    screen: ThrottleScreen,
    onOpen: () -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val line = stringResource(R.string.throttle_line)
    val open =
        stringResource(
            when (screen) {
                ThrottleScreen.DeveloperOptions -> R.string.throttle_open_developer_options
                ThrottleScreen.AboutPhone -> R.string.throttle_open_about_phone
            },
        )
    val notNow = stringResource(R.string.throttle_not_now)
    val detail: @Composable () -> Unit = {
        when (screen) {
            ThrottleScreen.DeveloperOptions -> {
                Unit
            }

            ThrottleScreen.AboutPhone -> {
                Text(
                    text = stringResource(R.string.throttle_hidden),
                    color = WartuiTheme.colors.text,
                    style = WartuiTheme.type.body,
                )
            }
        }
    }
    if (LocalInspectionMode.current) {
        ConfirmSheetContent(
            line = line,
            yes = open,
            no = notNow,
            destructive = false,
            onYes = onOpen,
            onNo = onClose,
            modifier = modifier,
        ) { detail() }
    } else {
        ConfirmSheet(line = line, onYes = onOpen, onNo = onClose, yes = open, no = notNow, onDismiss = onClose) { detail() }
    }
}

@Preview(widthDp = 411)
@Composable
private fun ThrottleSheetPreview() {
    PreviewFrame { ThrottleSheet(ThrottleScreen.DeveloperOptions, onOpen = {}, onClose = {}) }
}

@Preview(widthDp = 411)
@Composable
private fun ThrottleSheetHiddenPreview() {
    PreviewFrame { ThrottleSheet(ThrottleScreen.AboutPhone, onOpen = {}, onClose = {}) }
}
