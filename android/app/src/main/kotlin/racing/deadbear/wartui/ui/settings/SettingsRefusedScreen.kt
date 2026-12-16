package racing.deadbear.wartui.ui.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.BrokenRule
import racing.deadbear.wartui.core.SettingsException
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.Mark
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.Tone
import racing.deadbear.wartui.ui.kit.Wordmark
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * In place of the tabs when the settings cannot be opened: what is wrong, the file it is in, and
 * the reset. The confirmation is up while [confirmingReset] says so.
 */
@Composable
fun SettingsRefusedScreen(
    error: SettingsException,
    confirmingReset: Boolean,
    onReset: () -> Unit,
    onConfirmReset: () -> Unit,
    onCancelReset: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = WartuiTheme.colors
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .background(colors.ground)
                .statusBarsPadding()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Wordmark(Mark.Wartui)
        Text(text = stringResource(R.string.settings_refused_title), color = colors.fault, style = WartuiTheme.type.body)
        // What is wrong, in the file's own terms where it has them, so the operator can mend it by hand.
        Text(text = worded(error), color = colors.text, style = WartuiTheme.type.body)
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            StatusLine(stringResource(R.string.settings_refused_place), Tone.Hint)
            StatusLine(error.place, Tone.Text, maxLines = Int.MAX_VALUE)
        }
        Text(text = stringResource(R.string.settings_refused_why), color = colors.hint, style = WartuiTheme.type.body)
        BlockButton(text = stringResource(R.string.settings_reset), onClick = onReset, destructive = true)
        if (confirmingReset) ResetConfirm(onConfirmReset, onCancelReset)
    }
}

/** The reset's confirmation. A preview has no window for a sheet, so it draws the sheet's body in place. */
@Composable
private fun ResetConfirm(
    onYes: () -> Unit,
    onNo: () -> Unit,
) {
    val line = stringResource(R.string.settings_reset_confirm)
    if (LocalInspectionMode.current) {
        ConfirmSheetContent(
            line = line,
            yes = stringResource(R.string.confirm_yes),
            no = stringResource(R.string.confirm_no),
            destructive = true,
            onYes = onYes,
            onNo = onNo,
        )
    } else {
        ConfirmSheet(line = line, onYes = onYes, onNo = onNo, destructive = true)
    }
}

private val SettingsException.place: String
    get() =
        when (this) {
            is SettingsException.Read -> place
            is SettingsException.Malformed -> place
            is SettingsException.Invalid -> place
        }

@Composable
private fun worded(error: SettingsException): String =
    when (val line = refusalLine(error)) {
        is RefusalLine.Plain -> stringResource(line.text)
        is RefusalLine.At -> stringResource(line.text, line.detail)
        is RefusalLine.Broken -> stringResource(line.text, worded(line.rule))
    }

@Composable
private fun worded(rule: BrokenRule): String =
    when (rule) {
        is BrokenRule.GpsRate -> stringResource(R.string.settings_rule_gps_rate, rule.v1.toInt())
        BrokenRule.ForgottenMac -> stringResource(R.string.settings_rule_forgotten_mac)
        BrokenRule.ForgottenSerial -> stringResource(R.string.settings_rule_forgotten_serial)
        BrokenRule.ForgottenBluetoothAddress -> stringResource(R.string.settings_rule_forgotten_bluetooth_address)
        BrokenRule.EmptySsid -> stringResource(R.string.settings_rule_empty_ssid)
        is BrokenRule.LongSsid -> stringResource(R.string.settings_rule_long_ssid, rule.v1)
        is BrokenRule.ListedSsid -> stringResource(R.string.settings_rule_listed_ssid, rule.v1)
    }

// Previews, from sample errors. The text is sample data, not the app's wording.

private const val SAMPLE_PLACE = "/data/user/0/racing.deadbear.wartui/files/wartui.toml"

@Composable
private fun SettingsRefusedPreview(
    error: SettingsException,
    confirmingReset: Boolean = false,
) {
    PreviewFrame {
        SettingsRefusedScreen(
            error = error,
            confirmingReset = confirmingReset,
            onReset = {},
            onConfirmReset = {},
            onCancelReset = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun SettingsRefusedMalformedPreview() {
    SettingsRefusedPreview(SettingsException.Malformed(SAMPLE_PLACE, "line 4, column 9"))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun SettingsRefusedReadPreview() {
    SettingsRefusedPreview(SettingsException.Read(SAMPLE_PLACE))
}

@Preview(widthDp = 411, heightDp = 1100)
@Composable
private fun SettingsRefusedInvalidConfirmPreview() {
    SettingsRefusedPreview(
        SettingsException.Invalid(SAMPLE_PLACE, BrokenRule.ListedSsid("example-ssid")),
        confirmingReset = true,
    )
}
