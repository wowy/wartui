package racing.deadbear.wartui.ui.shell

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.boldStringResource

/**
 * Why Wartui asks for a permission ([line]), before Android's dialog, which says nothing of why. A
 * swipe, back or a tap outside answers nothing ([onDismiss]), unlike the kit's other sheets: NO
 * THANKS holds until Settings resets it, so only the button may say it.
 */
@Composable
fun PermissionWhySheet(
    line: CharSequence,
    onContinue: () -> Unit,
    onNoThanks: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    ConfirmSheet(
        line = line,
        onYes = onContinue,
        onNo = onNoThanks,
        modifier = modifier,
        yes = stringResource(R.string.permission_continue),
        no = stringResource(R.string.permission_no_thanks),
        onDismiss = onDismiss,
    )
}

@Preview(widthDp = 360)
@Composable
private fun LocationWhySheetPreview() {
    WhySheetPreview(boldStringResource(R.string.location_why))
}

@Preview(widthDp = 360)
@Composable
private fun NotificationsWhySheetPreview() {
    WhySheetPreview(stringResource(R.string.notifications_why))
}

@Preview(widthDp = 360)
@Composable
private fun BluetoothWhySheetPreview() {
    WhySheetPreview(stringResource(R.string.bluetooth_why))
}

@Composable
private fun WhySheetPreview(line: CharSequence) {
    PreviewFrame {
        ConfirmSheetContent(
            line = line,
            yes = stringResource(R.string.permission_continue),
            no = stringResource(R.string.permission_no_thanks),
            destructive = false,
            onYes = {},
            onNo = {},
        )
    }
}
