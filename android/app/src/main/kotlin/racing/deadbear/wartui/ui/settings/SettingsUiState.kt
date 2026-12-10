package racing.deadbear.wartui.ui.settings

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.platform.prefs.PhonePrefsState

/**
 * What the Settings tab and its pages draw. Every value, lock, note and line is the model's; the
 * phone's own preferences are [prefs].
 *
 * It carries no key's text and no format ticket. A key reads as its state alone, and the ticket
 * the operator's yes takes is the model's at the moment of the yes.
 */
@Immutable
data class SettingsUiState(
    /** The model's rows in the phone's group, as the model orders them. */
    val phoneRows: List<RowCard>,
    /** The model's rows in the device's group, each locked `no device` with none connected. */
    val deviceRows: List<RowCard>,
    /** The device section's title, `device 96:C4`, or null for the tab's own with no device. */
    val deviceTitle: TextLine?,
    /** The phone's own preferences, null until read: their rows take no tap until then. */
    val prefs: PhonePrefsState?,
    val keys: KeysShown,
    val excluded: List<String>,
    val excludedRefusal: TextLine?,
    /** Something is staged, which APPLY or DISCARD settles. */
    val dirty: Boolean,
    val sd: TextLine?,
    val canFormatSd: Boolean,
    /** The format confirmation's line while it is up. */
    val formatConfirm: TextLine?,
)
