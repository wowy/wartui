package racing.deadbear.wartui.ui.device

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.PairingShown
import racing.deadbear.wartui.core.RowKind
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.settings.ModelRow
import racing.deadbear.wartui.ui.settings.previewLine
import racing.deadbear.wartui.ui.settings.sampleRow
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** What the device settings page's taps call, each the ViewModel's action. */
data class DeviceSettingsActions(
    val onNudge: (SettingsRow, Byte) -> Unit,
    val onToggle: (SettingsRow) -> Unit,
    val onApply: () -> Unit,
    val onDiscard: () -> Unit,
    val onFormatSd: () -> Unit,
    val onConfirmFormat: () -> Unit,
    val onCancelFormat: () -> Unit,
    val onAllowPairing: () -> Unit,
    val onForgetPairings: () -> Unit,
    val onBack: () -> Unit,
)

/**
 * The device settings page, which the gear on the device's card opens: every setting the device
 * keeps, in one place, apart from the glance readings on the card. It is a page and not a sheet:
 * the device's rows, its SD card and pairing outgrow a sheet, and a page scrolls.
 *
 * The device's rows are staged: a step changes nothing on the device until APPLY sends them all
 * and saves them, and DISCARD drops them. Each row's lock is the
 * model's, so a row reads why it takes no tap, with the link down or while an update runs.
 * FORMAT SD CARD asks first, and its confirmation is drawn over the page.
 *
 * Where the model does not offer pairing, a hint takes ALLOW A NEW PAIRING's place. Over Bluetooth
 * this phone holds the device's one connection, and the device advertises to nobody while it does,
 * so a window this phone opened would let nobody in. Once this phone has let go, a power-cycle
 * opens the window.
 *
 * FORGET ALL PAIRINGS shows on every link, drawn as a wipe is: every phone and computer paired with
 * the device must pair again. Its confirmation says what follows over the link held.
 */
@Composable
fun DeviceSettingsPage(
    settings: DeviceSettingsShown,
    actions: DeviceSettingsActions,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        TitledBox(title = stringResource(R.string.device_settings_title), modifier = Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                settings.rows.forEach { ModelRow(it, actions.onNudge, actions.onToggle) }
                settings.sd?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
                if (settings.canFormatSd) {
                    BlockButton(
                        text = stringResource(R.string.settings_format_sd),
                        onClick = actions.onFormatSd,
                        modifier = Modifier.padding(top = 8.dp),
                        destructive = true,
                    )
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            BlockButton(
                text = stringResource(R.string.settings_apply),
                onClick = actions.onApply,
                modifier = Modifier.weight(1f),
                enabled = settings.dirty,
            )
            BlockButton(
                text = stringResource(R.string.settings_discard),
                onClick = actions.onDiscard,
                modifier = Modifier.weight(1f),
                enabled = settings.dirty,
            )
        }
        TitledBox(title = stringResource(R.string.device_pairing_title), modifier = Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                StatusLine(stringResource(R.string.device_bonds, settings.bonds.toInt(), settings.bondsMax.toInt()), KitTone.Text)
                if (settings.pairingOffered) {
                    PairingAction(settings, actions.onAllowPairing)
                } else {
                    StatusLine(stringResource(R.string.device_pairing_power_cycle), KitTone.Hint, maxLines = Int.MAX_VALUE)
                }
                ForgetAction(settings.forgetLock, actions.onForgetPairings)
            }
        }
        BlockButton(text = stringResource(R.string.settings_back), onClick = actions.onBack)
    }
}

@Composable
private fun PairingAction(
    settings: DeviceSettingsShown,
    onAllowPairing: () -> Unit,
) {
    // Until a phone or computer pairs, the window is open already and the lock line says so. The
    // button keeps its name, and the 2-minute line is left out.
    val text =
        when (val pairing = settings.pairing) {
            PairingShown.Closed -> stringResource(R.string.device_allow_pairing)
            is PairingShown.Open -> stringResource(R.string.device_pairing_open, pairing.secs.toInt())
            PairingShown.UntilBonded -> stringResource(R.string.device_allow_pairing)
        }
    BlockButton(text = text, onClick = onAllowPairing, enabled = settings.pairingTakesTap)
    settings.lock?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    if (settings.pairingExplained) {
        StatusLine(stringResource(R.string.device_pairing_explained), KitTone.Hint, maxLines = Int.MAX_VALUE)
    }
}

@Composable
private fun ForgetAction(
    lock: TextLine?,
    onForgetPairings: () -> Unit,
) {
    BlockButton(
        text = stringResource(R.string.device_forget_pairings),
        onClick = onForgetPairings,
        destructive = true,
        enabled = lock == null,
    )
    lock?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    StatusLine(stringResource(R.string.device_forget_pairings_explained), KitTone.Hint, maxLines = Int.MAX_VALUE)
}

// Previews: the lines are sample text, not the core's wording.

internal val NoPageActions =
    DeviceSettingsActions(
        onNudge = { _, _ -> },
        onToggle = {},
        onApply = {},
        onDiscard = {},
        onFormatSd = {},
        onConfirmFormat = {},
        onCancelFormat = {},
        onAllowPairing = {},
        onForgetPairings = {},
        onBack = {},
    )

private val SampleRows =
    listOf(
        sampleRow(SettingsRow.POOL, "US"),
        sampleRow(SettingsRow.PLANNER, "weighted"),
        sampleRow(SettingsRow.SPARSE_NODES, "auto"),
        sampleRow(SettingsRow.FAN, "40%"),
        sampleRow(SettingsRow.WARDRIVE_ESP, "on", RowKind.Switch(true), note = "open to any phone in range"),
        sampleRow(SettingsRow.SD_LOG, "on", RowKind.Switch(true)),
        sampleRow(SettingsRow.SD_SPEED, "fast", canStepUp = false),
        sampleRow(SettingsRow.GPS_RATE, "5 Hz"),
    )

/** Every row locked for [reason], as the model gives them with the link down or an update running. */
private fun lockedRows(reason: String) =
    SampleRows.map { card ->
        sampleRow(
            card.row,
            card.value.text,
            card.kind,
            lock = reason,
            canStepDown = false,
            canStepUp = false,
        )
    }

/** The page with a device connected over USB, a row staged, and every action open. */
internal val SamplePage =
    DeviceSettingsShown(
        rows = SampleRows,
        sd = previewLine("SD 29.7 GB, 29.6 GB free"),
        canFormatSd = true,
        formatConfirm = null,
        dirty = true,
        bonds = 2u,
        bondsMax = 4u,
        pairing = PairingShown.Closed,
        lock = null,
        pairingOffered = true,
        forgetLock = null,
    )

@Composable
private fun PagePreview(settings: DeviceSettingsShown) {
    PreviewFrame { DeviceSettingsPage(settings = settings, actions = NoPageActions) }
}

// Tall enough for the whole page, which scrolls on a phone.
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsPageDirtyPreview() {
    PagePreview(SamplePage)
}

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsPageLinkDownPreview() {
    val down = previewLine("link down", Tone.HINT)
    PagePreview(
        SamplePage.copy(
            rows = lockedRows("no device"),
            sd = null,
            canFormatSd = false,
            dirty = false,
            lock = down,
            forgetLock = down,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsPageUpdatingPreview() {
    val running = previewLine("an update is running", Tone.HINT)
    PagePreview(
        SamplePage.copy(
            rows = lockedRows("an update is running"),
            canFormatSd = false,
            dirty = false,
            lock = running,
            forgetLock = running,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsPageOverBluetoothPreview() {
    PagePreview(SamplePage.copy(dirty = false, pairingOffered = false))
}

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsPageCountingDownPreview() {
    PagePreview(SamplePage.copy(dirty = false, pairing = PairingShown.Open(102u)))
}

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsPageUntilBondedPreview() {
    PagePreview(
        SamplePage.copy(
            dirty = false,
            bonds = 0u,
            pairing = PairingShown.UntilBonded,
            lock = previewLine("open until a phone or computer pairs", Tone.HINT),
        ),
    )
}
