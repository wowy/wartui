package racing.deadbear.wartui.ui.device

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.BridgeCard
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.NearbyBridge
import racing.deadbear.wartui.core.NodeCard
import racing.deadbear.wartui.core.NodeUpdate
import racing.deadbear.wartui.core.PairingShown
import racing.deadbear.wartui.core.ReceiverCard
import racing.deadbear.wartui.core.Remedy
import racing.deadbear.wartui.core.SkyRow
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.UpdateModel
import racing.deadbear.wartui.core.UpdateOffer
import racing.deadbear.wartui.core.UpdateOutcome
import racing.deadbear.wartui.core.UpdateRunning
import racing.deadbear.wartui.platform.usb.UsbFailure
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.EmptyNodeTile
import racing.deadbear.wartui.ui.kit.NodeTile
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.SquareButton
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.settings.DestructiveConfirm
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.ui.toKit
import racing.deadbear.wartui.core.Tone as CoreTone
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** Tiles to a row: a 14-slot device fills two. */
private const val TILES_PER_ROW = 7

/** What the Device tab's taps call, each the ViewModel's action of the same name. */
data class DeviceActions(
    val onFind: () -> Unit,
    val onPick: (String) -> Unit,
    val onRemedy: (RemedyButton) -> Unit,
    val onConnectUsb: () -> Unit,
    val onSimulate: () -> Unit,
    val onCancel: () -> Unit,
    val onOpenSettings: () -> Unit,
    val settings: DeviceSettingsActions,
    val onConfirmForgetPairings: () -> Unit,
    val onPickTile: (UByte) -> Unit,
    val onPowerCycle: () -> Unit,
    val onConfirmPowerCycle: () -> Unit,
    val onShowSky: (Boolean) -> Unit,
    val onDisconnect: () -> Unit,
    val onConfirmDisconnect: () -> Unit,
    val onUpdate: () -> Unit,
    val onConfirmUpdate: () -> Unit,
    val onStopUpdate: () -> Unit,
    val onConfirmStopUpdate: () -> Unit,
    val onDismissUpdate: () -> Unit,
    val onCancelConfirm: () -> Unit,
)

/**
 * The Device tab, drawn from [state]. It holds no state: a confirmation is up while [state] says
 * so, and the device settings page takes the tab's place while [state] carries it.
 */
@Composable
fun DeviceScreen(
    state: DeviceUiState,
    actions: DeviceActions,
    modifier: Modifier = Modifier,
) {
    val settings = (state as? DeviceUiState.Connected)?.settings
    if (state is DeviceUiState.Connected && settings != null) {
        SettingsOpen(state, settings, actions, modifier)
    } else {
        Column(
            modifier =
                modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            when (state) {
                is DeviceUiState.Finding -> Finding(state, actions)
                is DeviceUiState.Connecting -> Connecting(state, actions)
                is DeviceUiState.ScanningAlone -> ScanningAlone(state, actions)
                is DeviceUiState.Connected -> Connected(state, actions)
            }
        }
    }
}

/**
 * The device settings page in the tab's place. It is the tab's own state, not a route: the core's
 * card decides whether it can be open, and a page that outlived the card would set nothing. The
 * system back gesture closes it as BACK does. FORGET ALL PAIRINGS' and the format's confirmations
 * are sheets over it, and the page stays under them. A preview has no window for a sheet, so it
 * draws a confirmation's body along the bottom, over the page. The page hides the Connected body,
 * so it carries that body's boxes that need the operator: the device on USB, and the update's.
 */
@Composable
private fun SettingsOpen(
    state: DeviceUiState.Connected,
    settings: DeviceSettingsShown,
    actions: DeviceActions,
    modifier: Modifier,
) {
    if (!LocalInspectionMode.current) BackHandler(onBack = actions.settings.onBack)
    Box(modifier = modifier.fillMaxSize()) {
        DeviceSettingsPage(settings = settings, actions = actions.settings) {
            state.usb?.let { UsbBox(it, actions.onConnectUsb) }
            state.update.running?.let { UpdateBox(it, actions.onStopUpdate) }
            state.update.outcome?.let { OutcomeBox(it, actions.onDismissUpdate) }
        }
        state.confirming?.let { Confirmation(it, actions, Modifier.align(Alignment.BottomCenter)) }
        settings.formatConfirm?.let { line ->
            DestructiveConfirm(
                line = line.text,
                onYes = actions.settings.onConfirmFormat,
                onNo = actions.settings.onCancelFormat,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
    }
}

@Composable
private fun Finding(
    state: DeviceUiState.Finding,
    actions: DeviceActions,
) {
    state.outcome?.let { OutcomeBox(it, actions.onDismissUpdate) }
    state.problem?.let { ProblemBox(it, actions.onRemedy) }
    state.usb?.let { UsbBox(it, actions.onConnectUsb) }
    TitledBox(title = stringResource(R.string.device_nearby_title), modifier = Modifier.fillMaxWidth()) {
        if (!state.searched) {
            StatusLine(stringResource(R.string.device_unsearched), KitTone.Hint, maxLines = Int.MAX_VALUE)
        }
        state.nearby.forEach { NearbyRow(it, state.locked, actions.onPick) }
    }
    val find =
        when {
            state.searching -> stringResource(R.string.device_searching)
            state.retryInS != null -> stringResource(R.string.device_find_in, state.retryInS.toInt())
            else -> stringResource(R.string.device_find)
        }
    BlockButton(text = find, onClick = actions.onFind, enabled = !state.locked)
    if (state.showSimulate) {
        BlockButton(text = stringResource(R.string.device_simulate), onClick = actions.onSimulate)
    }
    state.confirming?.let { Confirmation(it, actions) }
}

/** The device on the phone's USB port: why it is not in use, when that is known, and CONNECT. */
@Composable
private fun UsbBox(
    usb: UsbRow,
    onConnect: () -> Unit,
) {
    val title =
        when (usb) {
            is UsbRow.Plugged, is UsbRow.Failed -> stringResource(R.string.device_usb_title)
            UsbRow.Several -> stringResource(R.string.device_usb_several_title)
        }
    TitledBox(title = title, modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            when (usb) {
                is UsbRow.Plugged -> {
                    if (usb.refused) {
                        StatusLine(stringResource(R.string.device_usb_refused), KitTone.Warning, maxLines = Int.MAX_VALUE)
                    }
                    BlockButton(text = stringResource(R.string.device_usb_connect), onClick = onConnect, enabled = !usb.locked)
                }

                UsbRow.Several -> {
                    StatusLine(stringResource(R.string.device_usb_several), KitTone.Warning, maxLines = Int.MAX_VALUE)
                }

                is UsbRow.Failed -> {
                    Column {
                        StatusLine(usb.why.words(), KitTone.Fault, maxLines = Int.MAX_VALUE)
                        usb.detail?.let { StatusLine(it, KitTone.Hint, maxLines = Int.MAX_VALUE) }
                    }
                    BlockButton(text = stringResource(R.string.device_usb_connect), onClick = onConnect)
                }
            }
        }
    }
}

@Composable
private fun UsbFailure.words(): String =
    when (this) {
        UsbFailure.CouldNotOpen -> stringResource(R.string.device_usb_not_opened)
        UsbFailure.NotABridgePort -> stringResource(R.string.device_usb_not_usable)
        UsbFailure.DeviceRefused -> stringResource(R.string.device_usb_refused_by_device)
    }

/** A device to connect to. While [locked], it is drawn dim, as the kit draws a locked control. */
@Composable
private fun NearbyRow(
    nearby: NearbyBridge,
    locked: Boolean,
    onPick: (String) -> Unit,
) {
    val colors = WartuiTheme.colors
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(enabled = !locked, role = Role.Button) { onPick(nearby.key) },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RowText(nearby.name, if (locked) colors.dim else colors.text, Modifier.weight(1f))
        if (nearby.remembered) {
            RowText(stringResource(R.string.device_remembered), if (locked) colors.dim else colors.hint)
        }
    }
}

@Composable
private fun RowText(
    text: String,
    color: Color,
    modifier: Modifier = Modifier,
) {
    Text(
        text = text,
        modifier = modifier,
        color = color,
        style = WartuiTheme.type.body,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun Connecting(
    state: DeviceUiState.Connecting,
    actions: DeviceActions,
) {
    state.outcome?.let { OutcomeBox(it, actions.onDismissUpdate) }
    state.problem?.let { ProblemBox(it, actions.onRemedy) }
    state.usb?.let { UsbBox(it, actions.onConnectUsb) }
    TitledBox(title = stringResource(R.string.device_connecting_title), modifier = Modifier.fillMaxWidth()) {
        state.progress.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
    }
    BlockButton(text = stringResource(R.string.device_cancel), onClick = actions.onCancel)
}

/** A capture with no device: why nothing here connects one until it stops. */
@Composable
private fun ScanningAlone(
    state: DeviceUiState.ScanningAlone,
    actions: DeviceActions,
) {
    state.outcome?.let { OutcomeBox(it, actions.onDismissUpdate) }
    TitledBox(title = stringResource(R.string.device_nearby_title), modifier = Modifier.fillMaxWidth()) {
        StatusLine(stringResource(R.string.device_scanning_alone), KitTone.Hint, maxLines = Int.MAX_VALUE)
    }
}

/** Why the connection failed, and the buttons its remedy gives. Nothing dismisses it. */
@Composable
private fun ProblemBox(
    problem: ProblemShown,
    onRemedy: (RemedyButton) -> Unit,
) {
    TitledBox(title = stringResource(R.string.device_problem_title), modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column {
                StatusLine(problem.line, maxLines = Int.MAX_VALUE)
                problem.detail.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
            }
            problem.buttons.forEach { button -> RemedyButtonOf(button, problem, onRemedy) }
        }
    }
}

/** [button] of [problem]'s remedy. UPDATE draws with its offer, as the device's card does. */
@Composable
private fun RemedyButtonOf(
    button: RemedyButton,
    problem: ProblemShown,
    onRemedy: (RemedyButton) -> Unit,
) {
    val enabled = problem.enables(button)
    val onClick = { onRemedy(button) }
    when (button) {
        RemedyButton.TurnOn -> {
            BlockButton(text = stringResource(R.string.device_turn_on_bluetooth), onClick = onClick, enabled = enabled)
        }

        RemedyButton.Allow -> {
            BlockButton(text = stringResource(R.string.device_allow_bluetooth), onClick = onClick, enabled = enabled)
        }

        RemedyButton.AllowLocation -> {
            BlockButton(text = stringResource(R.string.device_allow_precise_location), onClick = onClick, enabled = enabled)
        }

        RemedyButton.TurnOnLocation -> {
            BlockButton(text = stringResource(R.string.device_turn_on_location), onClick = onClick, enabled = enabled)
        }

        RemedyButton.TryAgain -> {
            val text =
                problem.retryInS?.let { stringResource(R.string.device_try_again_in, it.toInt()) }
                    ?: stringResource(R.string.device_try_again)
            BlockButton(text = text, onClick = onClick, enabled = enabled)
        }

        RemedyButton.BluetoothSettings -> {
            BlockButton(text = stringResource(R.string.device_bluetooth_settings), onClick = onClick, enabled = enabled)
        }

        RemedyButton.Update -> {
            problem.update?.let { UpdateOffered(it, onClick, enabled) }
        }
    }
}

/** UPDATE, or with the offer's lock that line in its place, then what it brings up to date. */
@Composable
private fun UpdateOffered(
    offer: UpdateOffer,
    onUpdate: () -> Unit,
    enabled: Boolean = true,
) {
    val lock = offer.lock
    if (lock != null) {
        StatusLine(lock, maxLines = Int.MAX_VALUE)
    } else {
        BlockButton(text = stringResource(R.string.device_update), onClick = onUpdate, enabled = enabled)
    }
    if (offer.lines.isNotEmpty()) {
        Column { offer.lines.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) } }
    }
}

/**
 * The update running: its step, then a row for the device and each node, then STOP, or with the
 * model's stop lock that line in its place.
 */
@Composable
private fun UpdateBox(
    running: UpdateRunning,
    onStop: () -> Unit,
) {
    TitledBox(title = stringResource(R.string.device_update_running_title), modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column {
                StatusLine(running.step, maxLines = Int.MAX_VALUE)
                running.device?.let { UpdateRow(it) }
                running.nodes.forEach { UpdateRow(it) }
            }
            val lock = running.stopLock
            if (lock != null) {
                StatusLine(lock, maxLines = Int.MAX_VALUE)
            } else {
                BlockButton(text = stringResource(R.string.device_update_stop), onClick = onStop)
            }
        }
    }
}

/** One row of the update running: the label, then its line, which carries the percent. */
@Composable
private fun UpdateRow(row: NodeUpdate) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        StatusLine(row.label, KitTone.Text, modifier = Modifier.widthIn(min = 56.dp))
        StatusLine(row.line, modifier = Modifier.weight(1f), maxLines = Int.MAX_VALUE)
    }
}

/** How the last update ended, until DISMISS. */
@Composable
private fun OutcomeBox(
    outcome: UpdateOutcome,
    onDismiss: () -> Unit,
) {
    TitledBox(title = stringResource(R.string.device_update_outcome_title), modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column {
                outcome.device?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
                StatusLine(outcome.line, maxLines = Int.MAX_VALUE)
                outcome.failed.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
                outcome.warnings.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
            }
            BlockButton(text = stringResource(R.string.device_update_dismiss), onClick = onDismiss)
        }
    }
}

@Composable
private fun Connected(
    state: DeviceUiState.Connected,
    actions: DeviceActions,
) {
    state.usb?.let { UsbBox(it, actions.onConnectUsb) }
    // While an update runs, its progress box shows the steps, and the offer would only repeat them.
    val offer = state.update.offer.takeIf { state.update.running == null }
    state.card?.let { DeviceCard(it, offer, actions.onOpenSettings, actions.onUpdate) }
    // An update from an incompatible device's problem has no card, and still shows its progress.
    state.update.running?.let { UpdateBox(it, actions.onStopUpdate) }
    state.update.outcome?.let { OutcomeBox(it, actions.onDismissUpdate) }
    TitledBox(title = state.nodesLine.text, modifier = Modifier.fillMaxWidth()) {
        NodeGrid(state.tiles, state.picked, actions.onPickTile)
    }
    state.picked?.let { NodeBox(it, actions.onPowerCycle) }
    state.receiver?.let { ReceiverBox(it, state.skyOpen, actions.onShowSky) }
    val told = state.faults + state.notes
    if (told.isNotEmpty()) {
        TitledBox(title = stringResource(R.string.device_faults_title), modifier = Modifier.fillMaxWidth()) {
            told.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
        }
    }
    BlockButton(text = stringResource(R.string.device_disconnect), onClick = actions.onDisconnect)
    state.confirming?.let { Confirmation(it, actions) }
}

/**
 * The confirmation that is up. Each line of an update's, and of FORGET ALL PAIRINGS', is the
 * model's. A preview draws it where [modifier] places it.
 */
@Composable
private fun Confirmation(
    confirming: Confirming,
    actions: DeviceActions,
    modifier: Modifier = Modifier,
) {
    when (confirming) {
        is Confirming.PowerCycle -> {
            Confirm(
                line = stringResource(R.string.device_power_cycle_confirm, confirming.label),
                onYes = actions.onConfirmPowerCycle,
                onNo = actions.onCancelConfirm,
                modifier = modifier,
            )
        }

        is Confirming.Disconnect -> {
            Confirm(line = confirming.line.text, onYes = actions.onConfirmDisconnect, onNo = actions.onCancelConfirm, modifier = modifier)
        }

        is Confirming.Update -> {
            Confirm(
                line = stringResource(R.string.device_update_confirm),
                onYes = actions.onConfirmUpdate,
                onNo = actions.onCancelConfirm,
                modifier = modifier,
            ) {
                Column { confirming.lines.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) } }
                StatusLine(confirming.warning, maxLines = Int.MAX_VALUE)
            }
        }

        Confirming.StopUpdate -> {
            Confirm(
                line = stringResource(R.string.device_update_stop_confirm),
                onYes = actions.onConfirmStopUpdate,
                onNo = actions.onCancelConfirm,
                modifier = modifier,
            )
        }

        is Confirming.ForgetPairings -> {
            // The model always gives the question first.
            Confirm(
                line =
                    confirming.lines
                        .firstOrNull()
                        ?.text
                        .orEmpty(),
                onYes = actions.onConfirmForgetPairings,
                onNo = actions.onCancelConfirm,
                modifier = modifier,
                yes = stringResource(R.string.device_forget_pairings_yes),
                destructive = true,
            ) {
                confirming.lines.drop(1).forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
            }
        }
    }
}

/**
 * The device at a glance: its link, firmware and health, its bonds, and UPDATE when [offer] is
 * given. What the operator sets on the device is behind the gear, on the device settings page, so
 * the card stays readings. The gear takes a tap with the link down too: the page says why each
 * row and action is locked.
 */
@Composable
private fun DeviceCard(
    card: BridgeCard,
    offer: UpdateOffer?,
    onOpenSettings: () -> Unit,
    onUpdate: () -> Unit,
) {
    TitledBox(title = card.name.text, modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    StatusLine(card.link, modifier = Modifier.weight(1f), maxLines = Int.MAX_VALUE)
                    SquareButton(
                        icon = painterResource(R.drawable.gear),
                        label = stringResource(R.string.device_settings),
                        onClick = onOpenSettings,
                    )
                }
                Lines(card.firmware, card.uptime)
                Lines(card.temperature, card.fan)
                card.sd?.let { StatusLine(it) }
                StatusLine(card.bonds)
            }
            offer?.let { UpdateOffered(it, onUpdate) }
        }
    }
}

/**
 * A tile per slot, seven to a row. Seven fit 360 dp only under 48 dp wide, so each tile's touch
 * target is padded to 48 dp tall instead.
 */
@Composable
private fun NodeGrid(
    tiles: List<NodeCard?>,
    picked: NodeCard?,
    onPickTile: (UByte) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        tiles.chunked(TILES_PER_ROW).forEach { row ->
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                row.forEach { node -> Tile(node, node != null && node.slot == picked?.slot, onPickTile, Modifier.weight(1f)) }
                repeat(TILES_PER_ROW - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun Tile(
    node: NodeCard?,
    picked: Boolean,
    onPickTile: (UByte) -> Unit,
    modifier: Modifier,
) {
    val touch =
        if (node == null) {
            Modifier
        } else {
            Modifier.clickable(role = Role.Button) { onPickTile(node.slot) }
        }
    val mark = if (picked) Modifier.border(2.dp, WartuiTheme.colors.text) else Modifier
    Box(
        modifier =
            modifier
                .heightIn(min = 48.dp)
                .semantics { selected = picked }
                .then(touch)
                .then(mark),
        contentAlignment = Alignment.Center,
    ) {
        if (node == null) {
            EmptyNodeTile(label = "")
        } else {
            NodeTile(label = node.label, tone = node.status.tone.toKit(), state = node.status.text)
        }
    }
}

/** The picked node, and its power-cycle. */
@Composable
private fun NodeBox(
    node: NodeCard,
    onPowerCycle: () -> Unit,
) {
    TitledBox(title = node.label, modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column {
                StatusLine(node.status)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    StatusLine(node.tail, KitTone.Text)
                    StatusLine(node.firmware)
                    node.temperature?.let { StatusLine(it) }
                }
                StatusLine(node.share, maxLines = Int.MAX_VALUE)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    StatusLine(stringResource(R.string.device_sightings, node.sightings.toLong()), KitTone.Text)
                    StatusLine(stringResource(R.string.device_batches_lost, node.batchesLost.toLong()), KitTone.Text)
                }
                node.supply?.let { StatusLine(it) }
            }
            BlockButton(
                text = stringResource(R.string.device_power_cycle, node.label),
                onClick = onPowerCycle,
                enabled = node.powerCycleLock == null,
            )
            node.powerCycleLock?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
        }
    }
}

/** The device's GPS receiver, and its sky while open. */
@Composable
private fun ReceiverBox(
    receiver: ReceiverCard,
    skyOpen: Boolean,
    onShowSky: (Boolean) -> Unit,
) {
    TitledBox(title = stringResource(R.string.device_receiver_title), modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Column {
                StatusLine(receiver.status)
                receiver.solution.forEach { StatusLine(it) }
            }
            if (skyOpen && receiver.sky.isNotEmpty()) {
                Column { receiver.sky.forEach { Satellite(it) } }
            }
            val text = if (skyOpen) R.string.device_hide_sky else R.string.device_show_sky
            BlockButton(text = stringResource(text), onClick = { onShowSky(!skyOpen) })
        }
    }
}

@Composable
private fun Satellite(row: SkyRow) {
    val signal =
        row.snr?.let { stringResource(R.string.device_sky_snr, it.toInt()) }
            ?: stringResource(R.string.device_sky_untracked)
    val used = if (row.used) stringResource(R.string.device_sky_used) else ""
    val tone = if (row.snr == null) KitTone.Hint else KitTone.Text
    StatusLine(stringResource(R.string.device_sky_row, row.system, row.prn.toInt(), signal, used), tone)
}

/**
 * A confirmation. A preview has no window for a sheet, so it draws the sheet's body in place, where
 * [modifier] puts it.
 */
@Composable
private fun Confirm(
    line: String,
    onYes: () -> Unit,
    onNo: () -> Unit,
    yes: String = stringResource(R.string.confirm_yes),
    destructive: Boolean = false,
    modifier: Modifier = Modifier,
    detail: @Composable ColumnScope.() -> Unit = {},
) {
    if (LocalInspectionMode.current) {
        ConfirmSheetContent(
            line = line,
            yes = yes,
            no = stringResource(R.string.confirm_no),
            destructive = destructive,
            onYes = onYes,
            onNo = onNo,
            modifier = modifier,
            detail = detail,
        )
    } else {
        ConfirmSheet(line = line, onYes = onYes, onNo = onNo, yes = yes, destructive = destructive, detail = detail)
    }
}

/** Lines that share a row while they fit. */
@Composable
private fun Lines(vararg lines: TextLine?) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
        lines.forEach { line -> line?.let { StatusLine(it) } }
    }
}

// Previews: one per screen, from sample states. The text is sample data, not the app's wording,
// and the addresses are locally administered.

private fun line(
    text: String,
    tone: CoreTone = CoreTone.TEXT,
) = TextLine(text, tone)

internal val NoDeviceActions =
    DeviceActions(
        onFind = {},
        onPick = {},
        onRemedy = {},
        onConnectUsb = {},
        onSimulate = {},
        onCancel = {},
        onOpenSettings = {},
        settings = NoPageActions,
        onConfirmForgetPairings = {},
        onPickTile = {},
        onPowerCycle = {},
        onConfirmPowerCycle = {},
        onShowSky = {},
        onDisconnect = {},
        onConfirmDisconnect = {},
        onUpdate = {},
        onConfirmUpdate = {},
        onStopUpdate = {},
        onConfirmStopUpdate = {},
        onDismissUpdate = {},
        onCancelConfirm = {},
    )

private val SampleNearby =
    listOf(
        NearbyBridge(name = "wartui 44:C0", key = "44:C0", remembered = true),
        NearbyBridge(name = "wartui 10:5E", key = "10:5E", remembered = false),
    )

private val SampleFinding =
    DeviceUiState.Finding(
        nearby = emptyList(),
        searched = false,
        searching = false,
        retryInS = null,
        locked = false,
        problem = null,
        usb = null,
        showSimulate = true,
        outcome = null,
        confirming = null,
    )

private val SampleCard =
    BridgeCard(
        name = line("device 44:C0"),
        link = line("bluetooth, MTU 182", CoreTone.OK),
        firmware = line("firmware 0.7.0"),
        uptime = line("up 2 h 14 min"),
        temperature = line("41 °C"),
        fan = line("fan 40%, 3,200 rpm"),
        sd = line("SD 29.7 GB, 29.6 GB free"),
        bonds = line("bonds 2 of 4"),
        pairing = PairingShown.Closed,
        pairingLock = null,
        pairingOffered = true,
        forgetLock = null,
        forgetConfirm = emptyList(),
    )

/** [SampleCard] with the link down, which leaves the core no status to word. */
private val SampleLinkDownCard =
    SampleCard.copy(
        link = line("reconnecting", CoreTone.WARNING),
        uptime = line("uptime unknown", CoreTone.HINT),
        temperature = null,
        fan = null,
        sd = null,
        bonds = line("bonds unknown", CoreTone.HINT),
        pairingLock = line("link down", CoreTone.HINT),
    )

private fun sampleNode(
    slot: Int,
    status: TextLine = line("alive", CoreTone.OK),
) = NodeCard(
    slot = slot.toUByte(),
    tile = slot.toUByte(),
    label = "N${slot + 1}",
    status = status,
    tail = "57:84",
    firmware = line("v0.1.0"),
    share = line("channels 36,40,44"),
    sightings = 312UL,
    batchesLost = 0UL,
    temperature = line("41 °C"),
    supply = null,
    powerCycleLock = null,
)

private val SampleNodes =
    (0 until 13).map { slot -> if (slot == 3) sampleNode(slot, line("stale", CoreTone.WARNING)) else sampleNode(slot) }

private val SampleReceiver =
    ReceiverCard(
        status = line("3D fix (DGPS)", CoreTone.OK),
        solution = listOf(line("9 satellites used"), line("12:34:56 UTC"), line("altitude 41 m")),
        sky =
            listOf(
                SkyRow(system = "GPS", prn = 5u, snr = 41u, used = true),
                SkyRow(system = "GPS", prn = 12u, snr = 36u, used = true),
                SkyRow(system = "Galileo", prn = 7u, snr = 29u, used = false),
                SkyRow(system = "GLONASS", prn = 3u, snr = null, used = false),
            ),
    )

internal val SampleConnected =
    DeviceUiState.Connected(
        card = SampleCard,
        update = UpdateModel(offer = null, running = null, outcome = null),
        nodesLine = line("12 ok, 1 stale", CoreTone.WARNING),
        tiles = SampleNodes + List(1) { null },
        picked = null,
        receiver = null,
        skyOpen = false,
        faults = listOf(line("N4 restarted: brownout (x3)", CoreTone.FAULT)),
        notes = emptyList(),
        usb = null,
        confirming = null,
        settings = null,
    )

@Composable
private fun DevicePreview(state: DeviceUiState) {
    PreviewFrame { DeviceScreen(state = state, actions = NoDeviceActions) }
}

/** A problem as the Connecting screen shows it: every button its remedy gives. */
private fun problem(
    remedy: Remedy,
    vararg lines: String,
    retryInS: UInt? = null,
    buttons: List<RemedyButton> = connectingButtons(remedy),
    update: UpdateOffer? = null,
) = ProblemShown(
    line = line(lines.first(), CoreTone.FAULT),
    detail = lines.drop(1).map { line(it, CoreTone.HINT) },
    buttons = buttons,
    retryInS = retryInS,
    locked = retryInS != null,
    update = update,
)

/** A problem as the Finding screen shows it, naming the device [bridge] or none, with [update] offered or none. */
private fun findingProblem(
    remedy: Remedy,
    vararg lines: String,
    bridge: String? = SAMPLE_KEY,
    over: LinkOver = LinkOver.BLUETOOTH,
    retryInS: UInt? = null,
    update: UpdateOffer? = null,
) = problem(remedy, *lines, retryInS = retryInS, buttons = findingButtons(remedy, bridge, over, update != null), update = update)

private const val SAMPLE_KEY = "44:C0"

private val NoneAdvertising =
    arrayOf(
        "no wartui device is advertising",
        "power it and come closer",
        "another phone or computer may already be connected to it",
    )

@Composable
private fun RemedyPreview(problem: ProblemShown) {
    DevicePreview(SampleFinding.copy(nearby = SampleNearby, searched = true, problem = problem))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceNoDevicePreview() {
    DevicePreview(SampleFinding)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DevicePickerPreview() {
    DevicePreview(SampleFinding.copy(nearby = SampleNearby, searched = true))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceSearchingPreview() {
    DevicePreview(SampleFinding.copy(searching = true, locked = true))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceRetryCountdownPreview() {
    DevicePreview(
        SampleFinding.copy(
            nearby = SampleNearby,
            searched = true,
            retryInS = 22u,
            locked = true,
            problem = findingProblem(Remedy.RETRY, *NoneAdvertising, retryInS = 22u),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceConnectingPreview() {
    DevicePreview(
        DeviceUiState.Connecting(
            progress = listOf(line("connecting to 44:C0", CoreTone.HINT), line("connected, waiting", CoreTone.HINT)),
            problem = null,
            usb = null,
            outcome = null,
        ),
    )
}

/** A capture from the phone's own radios runs. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceScanningAlonePreview() {
    DevicePreview(DeviceUiState.ScanningAlone(outcome = null))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUsbPluggedPreview() {
    DevicePreview(SampleFinding.copy(nearby = SampleNearby, searched = true, usb = UsbRow.Plugged(refused = false, locked = false)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUsbAskingPreview() {
    DevicePreview(SampleFinding.copy(usb = UsbRow.Plugged(refused = false, locked = true)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUsbRefusedPreview() {
    DevicePreview(SampleFinding.copy(usb = UsbRow.Plugged(refused = true, locked = false)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUsbSeveralPreview() {
    DevicePreview(SampleFinding.copy(usb = UsbRow.Several))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUsbNotOpenedPreview() {
    DevicePreview(SampleFinding.copy(usb = UsbRow.Failed(UsbFailure.CouldNotOpen, detail = null)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUsbFailedPreview() {
    val detail = "the device did not give its serial number: unplug it and plug it back in"
    DevicePreview(SampleFinding.copy(usb = UsbRow.Failed(UsbFailure.DeviceRefused, detail)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUsbProblemPreview() {
    // A scan start is held, which locks FIND DEVICES alone.
    DevicePreview(
        SampleFinding.copy(
            retryInS = 22u,
            locked = true,
            problem = findingProblem(Remedy.RETRY, "the USB connection dropped", bridge = null, over = LinkOver.USB),
            usb = UsbRow.Plugged(refused = false, locked = false),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceConnectingWithUsbPreview() {
    DevicePreview(
        DeviceUiState.Connecting(
            progress = listOf(line("connecting to 44:C0", CoreTone.HINT)),
            problem = null,
            usb = UsbRow.Plugged(refused = false, locked = false),
            outcome = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceTurnBluetoothOnPreview() {
    RemedyPreview(findingProblem(Remedy.TURN_BLUETOOTH_ON, "Bluetooth is off"))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceGrantBluetoothPreview() {
    RemedyPreview(findingProblem(Remedy.GRANT_BLUETOOTH, "wartui needs Bluetooth permission to reach the device"))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceGrantLocationPreview() {
    RemedyPreview(findingProblem(Remedy.GRANT_LOCATION, "wartui needs precise location to find the device over Bluetooth"))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceTurnLocationOnPreview() {
    RemedyPreview(findingProblem(Remedy.TURN_LOCATION_ON, "location is off, so this phone cannot find the device over Bluetooth"))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceRetryPreview() {
    RemedyPreview(findingProblem(Remedy.RETRY, "the link closed"))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceNoneHeardPreview() {
    // A search that heard nothing names no device: FIND DEVICES is its retry.
    DevicePreview(SampleFinding.copy(searched = true, problem = findingProblem(Remedy.RETRY, *NoneAdvertising, bridge = null)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceAcceptPairingPreview() {
    DevicePreview(
        DeviceUiState.Connecting(
            progress = listOf(line("connecting to 44:C0", CoreTone.HINT), line("connected, waiting", CoreTone.HINT)),
            problem =
                problem(
                    Remedy.ACCEPT_PAIRING,
                    "accept the pairing request on this phone",
                    "Android may show it as a notification: pull down to find it",
                ),
            usb = null,
            outcome = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DevicePowerCycleBridgePreview() {
    RemedyPreview(
        findingProblem(
            Remedy.POWER_CYCLE_BRIDGE,
            "the device refused this phone",
            "power-cycle the device and connect within 2 minutes, " +
                "or open its pairing window from a phone or computer on its DATA port",
            "if this phone was paired before, forget the device in Bluetooth settings first",
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceForgetInSystemSettingsPreview() {
    RemedyPreview(
        findingProblem(
            Remedy.FORGET_IN_SYSTEM_SETTINGS,
            "forget the device in Bluetooth settings, then pair again",
            "the device no longer has a pairing with this phone",
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DevicePhoneForgotPairingPreview() {
    // The phone forgot the device: TRY AGAIN is the operator's connect, which may pair.
    RemedyPreview(
        findingProblem(
            Remedy.RETRY,
            "this phone no longer has a pairing with the device",
            "power-cycle the device, then tap TRY AGAIN within 2 minutes and accept the pairing request, " +
                "or open its pairing window first from a phone or computer on its DATA port",
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateBridgePreview() {
    // The model offers the device's step alone: no node is heard over an incompatible device.
    RemedyPreview(
        findingProblem(
            Remedy.UPDATE_BRIDGE,
            "the device runs firmware 0.6.0, and this app 0.7.0",
            "tap UPDATE to bring the device to this app's firmware",
            update = SampleOffer.copy(lines = SampleOffer.lines.take(1)),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateAppPreview() {
    RemedyPreview(
        findingProblem(Remedy.UPDATE_APP, "the device runs firmware 0.8.0, and this app 0.7.0", "update the app"),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceWaitPreview() {
    DevicePreview(
        DeviceUiState.Connecting(
            progress = listOf(line("connecting to 44:C0", CoreTone.HINT), line("connected, waiting", CoreTone.HINT)),
            problem = problem(Remedy.WAIT, "connected, but the device has not answered"),
            usb = null,
            outcome = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceConnectedPickedPreview() {
    DevicePreview(SampleConnected.copy(picked = SampleNodes[3]))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceConnectedReceiverPreview() {
    DevicePreview(SampleConnected.copy(receiver = SampleReceiver, skyOpen = true))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceConnectedLinkDownPreview() {
    DevicePreview(SampleConnected.copy(card = SampleLinkDownCard))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceConnectedUsbFailedPreview() {
    DevicePreview(
        SampleConnected.copy(
            card = SampleLinkDownCard,
            usb = UsbRow.Failed(UsbFailure.CouldNotOpen, detail = null),
        ),
    )
}

/** The device settings page in the tab's place, opened from the card's gear. */
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsOpenPreview() {
    DevicePreview(SampleConnected.copy(settings = SamplePage))
}

/** The page open while an update runs: its progress and STOP above the locked rows. */
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsUpdatingPreview() {
    DevicePreview(updating(SampleDeviceStep).copy(settings = SampleUpdatingPage))
}

/** The page open with the device on the phone's USB port: CONNECT above the rows. */
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsUsbPreview() {
    DevicePreview(
        SampleConnected.copy(
            usb = UsbRow.Plugged(refused = false, locked = false),
            settings = SamplePage.copy(dirty = false),
        ),
    )
}

/** FORMAT SD CARD's confirmation over the page. */
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsFormatConfirmPreview() {
    DevicePreview(
        SampleConnected.copy(
            settings = SamplePage.copy(formatConfirm = line("erase everything on the 29.7 GB card?", CoreTone.WARNING)),
        ),
    )
}

/** FORGET ALL PAIRINGS' confirmation over the page, which stays open under it. */
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun DeviceSettingsForgetConfirmPreview() {
    val lines = listOf(line("forget every pairing?"), line(SAMPLE_FORGET_BLUETOOTH, CoreTone.WARNING))
    DevicePreview(SampleConnected.copy(settings = SamplePage, confirming = Confirming.ForgetPairings(lines)))
}

private const val SAMPLE_FORGET_BLUETOOTH =
    "this phone's link will end. to reconnect, forget the device in Bluetooth settings, " +
        "then connect and accept the pairing request."

private const val SAMPLE_FORGET_USB =
    "every phone and computer paired with this device, this one included, must forget it " +
        "in its Bluetooth settings and pair again."

/** FORGET ALL PAIRINGS' confirmation over [card]'s link, with [follows] under its question. */
@Composable
private fun ForgetConfirmPreview(
    card: BridgeCard,
    vararg follows: String,
) {
    val lines = listOf(line("forget every pairing?")) + follows.map { line(it, CoreTone.WARNING) }
    DevicePreview(SampleConnected.copy(card = card, confirming = Confirming.ForgetPairings(lines)))
}

// Tall enough for the whole sheet, which a preview draws under the screen.
@Preview(widthDp = 411, heightDp = 1300)
@Composable
private fun DeviceForgetConfirmOverBluetoothPreview() {
    ForgetConfirmPreview(SampleCard, SAMPLE_FORGET_BLUETOOTH, "every other phone and computer must do the same.")
}

@Preview(widthDp = 411, heightDp = 1300)
@Composable
private fun DeviceForgetConfirmOverUsbPreview() {
    ForgetConfirmPreview(SampleCard.copy(link = line("usb", CoreTone.OK)), SAMPLE_FORGET_USB)
}

private const val SAMPLE_WARNING =
    "the device restarts into its new firmware first, and one whose update fails is recovered from a computer; " +
        "then each node stops scanning and restarts into the new firmware; one that fails keeps its own"

private val SampleOffer =
    UpdateOffer(
        lines = listOf(line("device 0.6.0 -> 0.7.0"), line("13 nodes 0.1.0 -> 0.2.0")),
        warning = line(SAMPLE_WARNING, CoreTone.WARNING),
        lock = null,
    )

/** The model while an update runs: pairing and the offer locked, and [running]. */
private fun updating(running: UpdateRunning) =
    SampleConnected.copy(
        card = SampleCard.copy(pairingLock = line("an update is running", CoreTone.HINT)),
        update =
            UpdateModel(
                offer = SampleOffer.copy(lock = line("an update is running", CoreTone.HINT)),
                running = running,
                outcome = null,
            ),
    )

private fun updateRow(
    label: String,
    text: String,
    tone: CoreTone = CoreTone.TEXT,
    percent: UByte? = null,
) = NodeUpdate(label = label, line = line(text, tone), percent = percent)

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateOfferedPreview() {
    DevicePreview(SampleConnected.copy(update = UpdateModel(offer = SampleOffer, running = null, outcome = null)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateLockedPreview() {
    val locked = SampleOffer.copy(lock = line("a capture runs", CoreTone.HINT))
    DevicePreview(SampleConnected.copy(update = UpdateModel(offer = locked, running = null, outcome = null)))
}

// Tall enough for the whole sheet, which a preview draws under the screen.
@Preview(widthDp = 411, heightDp = 1300)
@Composable
private fun DeviceUpdateConfirmPreview() {
    DevicePreview(
        SampleConnected.copy(
            update = UpdateModel(offer = SampleOffer, running = null, outcome = null),
            confirming = Confirming.Update(SampleOffer.lines, SampleOffer.warning),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateDownloadingPreview() {
    val step = line("downloading the release", CoreTone.HINT)
    DevicePreview(updating(UpdateRunning(step = step, nodes = emptyList(), stopLock = null, device = null, noticeLine = null)))
}

/** The device's own step of an update, with STOP open. */
internal val SampleDeviceStep =
    UpdateRunning(
        step = line("updating the device", CoreTone.HINT),
        nodes = emptyList(),
        stopLock = null,
        device = updateRow("device", "0.6.0 -> 0.7.0  41%", percent = 41u),
        noticeLine = "0.6.0 -> 0.7.0  41%",
    )

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateDeviceStepPreview() {
    DevicePreview(updating(SampleDeviceStep))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateNodesStepPreview() {
    val nodes =
        listOf(
            updateRow("N1", "0.1.0 -> 0.2.0  done"),
            updateRow("N2", "0.1.0 -> 0.2.0  41%", percent = 41u),
            updateRow("N3", "0.1.0 -> 0.2.0  waiting"),
        )
    val running =
        UpdateRunning(
            step = line("updating 13 nodes", CoreTone.HINT),
            nodes = nodes,
            stopLock = null,
            device = updateRow("device", "0.6.0 -> 0.7.0  confirmed", CoreTone.OK),
            noticeLine = "1 of 13 done, 41%",
        )
    DevicePreview(updating(running))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateStopLockedPreview() {
    val running =
        UpdateRunning(
            step = line("updating the device", CoreTone.HINT),
            nodes = emptyList(),
            stopLock = line("the device is installing its new firmware: the update runs to its end", CoreTone.HINT),
            device = updateRow("device", "0.6.0 -> 0.7.0  installing"),
            noticeLine = "0.6.0 -> 0.7.0  installing",
        )
    DevicePreview(updating(running))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun DeviceUpdateOutcomeFailedPreview() {
    val restart =
        "the nodes were not restarted one after another: the device did not answer within 30 s. " +
            "They may miss networks until the device is switched off and on"
    val outcome =
        UpdateOutcome(
            line = line("1 of 13 nodes failed to update", CoreTone.FAULT),
            failed = listOf(line("N9  failed: no answer", CoreTone.FAULT)),
            warnings = listOf(line(restart, CoreTone.WARNING)),
            device = line("device 0.7.0, confirmed", CoreTone.OK),
        )
    // N9 is still behind, so UPDATE offers it again.
    val offer = SampleOffer.copy(lines = listOf(line("1 node 0.1.0 -> 0.2.0")))
    DevicePreview(SampleConnected.copy(update = UpdateModel(offer = offer, running = null, outcome = outcome)))
}
