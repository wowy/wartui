package racing.deadbear.wartui.ui.device

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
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
import racing.deadbear.wartui.ui.kit.ActionBar
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.settings.ModelRow
import racing.deadbear.wartui.ui.settings.previewLine
import racing.deadbear.wartui.ui.settings.sampleRow
import racing.deadbear.wartui.ui.theme.WartuiTheme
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
 * and saves them, and DISCARD drops them. The two float over the page's bottom while a row is
 * staged, and only then, so neither waits below the fold unseen; leaving the page discards, which
 * the ViewModel does. Each row's lock is the model's, so a row reads why it takes no tap, with the
 * link down or while an update runs.
 * FORMAT SD CARD asks first, and its confirmation is drawn over the page.
 *
 * Where the model does not offer pairing, a hint takes ALLOW A NEW PAIRING's place. Over Bluetooth
 * this phone holds the device's one connection, and the device advertises to nobody while it does,
 * so a window this phone opened would let nobody in. Once this phone has let go, a power-cycle
 * opens the window.
 *
 * FORGET ALL PAIRINGS shows on every link, drawn as a wipe is: every phone and computer paired with
 * the device must pair again. Its confirmation says what follows over the link held.
 *
 * [top] draws above the device's rows. The page stays open across the link's stages and takes the
 * whole tab, so what needs the operator in those stages, the device on USB with CONNECT and an
 * update's progress or outcome, shows on it too. The tab fills it, which keeps the page to its own
 * state.
 */
@Composable
fun DeviceSettingsPage(
    settings: DeviceSettingsShown,
    actions: DeviceSettingsActions,
    modifier: Modifier = Modifier,
    top: @Composable ColumnScope.() -> Unit = {},
) {
    // The bar's height as last laid out, so the page's end scrolls clear of it.
    var barHeight by remember { mutableIntStateOf(0) }
    val clearance = if (settings.dirty) with(LocalDensity.current) { barHeight.toDp() } else 0.dp
    Box(modifier = modifier.fillMaxSize()) {
        Column(
            modifier =
                Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp)
                    .padding(bottom = clearance),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            top()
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
            TitledBox(title = stringResource(R.string.device_pairing_title), modifier = Modifier.fillMaxWidth()) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    StatusLine(settings.bonds)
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
        ActionBar(
            visible = settings.dirty,
            modifier = Modifier.align(Alignment.BottomCenter).onSizeChanged { barHeight = it.height },
        ) {
            BlockButton(text = stringResource(R.string.settings_apply), onClick = actions.onApply, modifier = Modifier.weight(1f))
            BlockButton(text = stringResource(R.string.settings_discard), onClick = actions.onDiscard, modifier = Modifier.weight(1f))
        }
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
        sampleRow(SettingsRow.WARDRIVE_ESP, "on", RowKind.Switch(true), note = "any phone in range can connect"),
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
        bonds = previewLine("2 of 4 pairings used"),
        pairing = PairingShown.Closed,
        lock = null,
        pairingOffered = true,
        forgetLock = null,
    )

/** The page edge to edge, as the tab draws it, so the bar spans the screen. */
@Composable
private fun PagePreview(settings: DeviceSettingsShown) {
    WartuiTheme {
        DeviceSettingsPage(
            settings = settings,
            actions = NoPageActions,
            modifier = Modifier.background(WartuiTheme.colors.ground),
        )
    }
}

/** Nothing staged, on a phone's screen: no bar. */
@Preview(widthDp = 411, heightDp = 891)
@Composable
private fun DeviceSettingsPageCleanPreview() {
    PagePreview(SamplePage.copy(dirty = false))
}

/** A row staged, on a phone's screen: APPLY and DISCARD float over the rows the page scrolls. */
@Preview(widthDp = 411, heightDp = 891)
@Composable
private fun DeviceSettingsPageDirtyPhonePreview() {
    PagePreview(SamplePage)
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
            bonds = previewLine("pairings unknown", Tone.HINT),
            lock = down,
            forgetLock = down,
        ),
    )
}

/** The page while an update runs: every row and action locked for it. */
internal val SampleUpdatingPage =
    previewLine("an update is running", Tone.HINT).let { running ->
        SamplePage.copy(
            rows = lockedRows("an update is running"),
            canFormatSd = false,
            dirty = false,
            lock = running,
            forgetLock = running,
        )
    }

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsPageUpdatingPreview() {
    PagePreview(SampleUpdatingPage)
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
            bonds = previewLine("0 of 4 pairings used"),
            pairing = PairingShown.UntilBonded,
            lock = previewLine("open until a phone or computer pairs", Tone.HINT),
        ),
    )
}
