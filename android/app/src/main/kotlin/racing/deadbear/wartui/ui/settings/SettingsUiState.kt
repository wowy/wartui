package racing.deadbear.wartui.ui.settings

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.StreetsKeepModel
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.platform.prefs.PhonePrefsState

/**
 * What the Settings tab and its pages draw. Every value, lock, note and line is the model's; the
 * phone's own preferences are [prefs].
 *
 * It carries no key whole and no format ticket. A saved key reads masked, as the model gives it,
 * and the ticket the operator's yes takes is the model's at the moment of the yes. The generated
 * `toString()` prints the masked keys, so this value is never logged or put in a string.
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
    /** Each key masked, or null where none is saved. */
    val keys: KeysShown,
    /** The key CLEAR's confirmation asks about while it is up. */
    val clearConfirm: KeyName?,
    val excluded: List<String>,
    val excludedRefusal: TextLine?,
    /** Something is staged, which APPLY or DISCARD settles. */
    val dirty: Boolean,
    val sd: TextLine?,
    val canFormatSd: Boolean,
    /** The format confirmation's line while it is up. */
    val formatConfirm: TextLine?,
    val map: MapPageState,
    /** The map's territory overlay, as the core gives it, for the map page's territories box. */
    val territory: TerritoryModel,
    /** The streets' keep for offline, as the core gives it, for the map page. */
    val streets: StreetsKeepModel,
    /**
     * Some message saying why before Android's dialog was answered NO THANKS, so the button that
     * shows it again takes a tap.
     */
    val skippedMessages: Boolean,
    /** The sheet about Android's Wi-Fi scan throttling, while it is up. */
    val throttleSheet: ThrottleScreen? = null,
    /** `phone Wi-Fi` and Android's Wi-Fi scan throttling are both on, so the note shows. */
    val throttleNote: Boolean = false,
)

/** Where the throttle sheet sends the operator: the switch's screen, or the way to show it. */
enum class ThrottleScreen {
    /** Developer options show, and hold the switch. */
    DeveloperOptions,

    /** Developer options are hidden: About phone's Build number shows them. */
    AboutPhone,
}

/** What the map page shows of the saved streets, which the phone alone keeps. */
@Immutable
data class MapPageState(
    /** The saved streets' size in bytes, read when the page opens and after a clear; null until then. */
    val saved: Long? = null,
    /** A clear runs, so CLEAR takes no tap. */
    val clearing: Boolean = false,
)

/** [name]'s saved key, masked, or null when none is saved. */
internal fun KeysShown.masked(name: KeyName): String? =
    when (name) {
        KeyName.WDGWARS -> wdgwars
        KeyName.WIGLE_NAME -> wigleName
        KeyName.WIGLE_TOKEN -> wigleToken
    }
