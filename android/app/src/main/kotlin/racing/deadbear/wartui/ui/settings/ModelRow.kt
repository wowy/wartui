package racing.deadbear.wartui.ui.settings

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.RowKind
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.ui.kit.StepperRow
import racing.deadbear.wartui.ui.kit.SwitchRow
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * A row of the model's, drawn as its kind says. A lock, or a note, shows under it. The Settings
 * tab draws the phone's rows with it and the device settings page the device's, so both read alike.
 */
@Composable
internal fun ModelRow(
    card: RowCard,
    onNudge: (SettingsRow, Byte) -> Unit,
    onToggle: (SettingsRow) -> Unit,
) {
    val label = stringResource(card.row.label())
    when (val kind = card.kind) {
        RowKind.Stepper -> {
            StepperRow(
                label = label,
                value = card.value.text,
                onDecrease = { onNudge(card.row, -1) },
                onIncrease = { onNudge(card.row, 1) },
                lockReason = card.lock?.text,
                canDecrease = card.canStepDown,
                canIncrease = card.canStepUp,
                note = card.note?.text,
            )
        }

        is RowKind.Switch -> {
            Column {
                SwitchRow(
                    label = label,
                    on = kind.on,
                    onToggle = { onToggle(card.row) },
                    lockReason = card.lock?.text,
                )
                card.note?.let { Text(text = it.text, color = WartuiTheme.colors.hint, style = WartuiTheme.type.small) }
            }
        }
    }
}
