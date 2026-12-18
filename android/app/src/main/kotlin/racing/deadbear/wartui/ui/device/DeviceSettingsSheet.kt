package racing.deadbear.wartui.ui.device

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.PairingShown
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.kit.WartuiSheet
import racing.deadbear.wartui.ui.kit.WartuiSheetContent
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/**
 * The device settings sheet, which the gear on the device's card opens: the bonds the device holds,
 * ALLOW A NEW PAIRING, which opens its pairing window, and FORGET ALL PAIRINGS, which asks first.
 * What the device keeps for itself lives here, apart from the glance readings on the card.
 *
 * Where the model does not offer pairing, a hint takes the button's place. Over Bluetooth this
 * phone holds the device's one connection, and the device advertises to nobody while it does, so
 * a window this phone opened would let nobody in. Once this phone has let go, a power-cycle opens
 * the window.
 *
 * FORGET ALL PAIRINGS shows on every link, drawn as a wipe is: every phone and computer paired with
 * the device must pair again. Its confirmation says what follows over the link held.
 *
 * It has no close button: a swipe, back or a tap outside calls [onDismiss].
 */
@Composable
fun DeviceSettingsSheet(
    settings: DeviceSettingsShown,
    onAllowPairing: () -> Unit,
    onForgetPairings: () -> Unit,
    onDismiss: () -> Unit,
) {
    WartuiSheet(onDismiss = onDismiss) {
        SettingsBody(settings, onAllowPairing, onForgetPairings)
    }
}

/** The sheet's body, apart from the sheet, which a preview cannot draw outside a window. */
@Composable
internal fun DeviceSettingsContent(
    settings: DeviceSettingsShown,
    onAllowPairing: () -> Unit,
    onForgetPairings: () -> Unit,
    modifier: Modifier = Modifier,
) {
    WartuiSheetContent(modifier = modifier) {
        SettingsBody(settings, onAllowPairing, onForgetPairings)
    }
}

@Composable
private fun ColumnScope.SettingsBody(
    settings: DeviceSettingsShown,
    onAllowPairing: () -> Unit,
    onForgetPairings: () -> Unit,
) {
    TitledBox(title = stringResource(R.string.device_settings_title), modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            StatusLine(stringResource(R.string.device_bonds, settings.bonds.toInt(), settings.bondsMax.toInt()), KitTone.Text)
            if (settings.pairingOffered) {
                PairingAction(settings, onAllowPairing)
            } else {
                StatusLine(stringResource(R.string.device_pairing_power_cycle), KitTone.Hint, maxLines = Int.MAX_VALUE)
            }
            ForgetAction(settings.forgetLock, onForgetPairings)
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

private val SampleSettings =
    DeviceSettingsShown(
        bonds = 2u,
        bondsMax = 4u,
        pairing = PairingShown.Closed,
        lock = null,
        pairingOffered = true,
        forgetLock = null,
    )

@Composable
private fun SettingsPreview(settings: DeviceSettingsShown) {
    PreviewFrame { DeviceSettingsContent(settings = settings, onAllowPairing = {}, onForgetPairings = {}) }
}

@Preview(widthDp = 360)
@Composable
private fun DeviceSettingsOfferedPreview() {
    SettingsPreview(SampleSettings)
}

@Preview(widthDp = 360)
@Composable
private fun DeviceSettingsOverBluetoothPreview() {
    SettingsPreview(SampleSettings.copy(pairingOffered = false))
}

@Preview(widthDp = 360)
@Composable
private fun DeviceSettingsCountingDownPreview() {
    SettingsPreview(SampleSettings.copy(pairing = PairingShown.Open(102u)))
}

@Preview(widthDp = 360)
@Composable
private fun DeviceSettingsUntilBondedPreview() {
    SettingsPreview(
        SampleSettings.copy(
            bonds = 0u,
            pairing = PairingShown.UntilBonded,
            lock = TextLine("open until a phone or computer pairs", Tone.HINT),
        ),
    )
}

@Preview(widthDp = 360)
@Composable
private fun DeviceSettingsLinkDownPreview() {
    val down = TextLine("link down", Tone.HINT)
    SettingsPreview(SampleSettings.copy(lock = down, forgetLock = down))
}
