package racing.deadbear.wartui.ui.shell

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.PreviewFrame

/**
 * Why Wartui asks for notifications, before Android's dialog, which says nothing of why. A swipe,
 * back or a tap outside answers [onNotNow], as the kit's sheet does for no.
 */
@Composable
fun NotificationsWhySheet(
    onContinue: () -> Unit,
    onNotNow: () -> Unit,
    modifier: Modifier = Modifier,
) {
    ConfirmSheet(
        line = stringResource(R.string.notifications_why),
        onYes = onContinue,
        onNo = onNotNow,
        modifier = modifier,
        yes = stringResource(R.string.notifications_continue),
        no = stringResource(R.string.notifications_not_now),
    )
}

@Preview(widthDp = 360)
@Composable
private fun NotificationsWhySheetPreview() {
    PreviewFrame {
        ConfirmSheetContent(
            line = stringResource(R.string.notifications_why),
            yes = stringResource(R.string.notifications_continue),
            no = stringResource(R.string.notifications_not_now),
            destructive = false,
            onYes = {},
            onNo = {},
        )
    }
}
