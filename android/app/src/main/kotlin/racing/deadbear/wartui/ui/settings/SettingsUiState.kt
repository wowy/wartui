package racing.deadbear.wartui.ui.settings

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.StreetsArea
import racing.deadbear.wartui.core.StreetsKeepModel
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.platform.prefs.PhonePrefsState

/**
 * What the Settings tab and its pages draw. Every value, lock, note and line is the model's; the
 * phone's own preferences are [prefs]. The device's rows are not here: the device settings page
 * draws them, from the Device tab's state.
 *
 * It carries no key whole. A saved key reads masked, as the model gives it. The generated
 * `toString()` prints the masked keys, so this value is never logged or put in a string.
 */
@Immutable
data class SettingsUiState(
    /** The model's rows in the phone's group, as the model orders them. Each saves at once. */
    val phoneRows: List<RowCard>,
    /**
     * The device section's title, `device 96:C4`, or null for the tab's own with no device. It is
     * given while the model has a device to set, so the way to the device settings page follows it.
     */
    val deviceTitle: TextLine?,
    /** The phone's own preferences, null until read: their rows take no tap until then. */
    val prefs: PhonePrefsState?,
    /** Each key masked, or null where none is saved. */
    val keys: KeysShown,
    /** The key CLEAR's confirmation asks about while it is up. */
    val clearConfirm: KeyName?,
    /** A line for each stored setting that could not be read or used. */
    val faults: List<TextLine>,
    val excluded: List<String>,
    val excludedRefusal: TextLine?,
    /** Why the excluded list takes no change, while the saved one cannot be read. [excluded] is empty then. */
    val excludedLock: TextLine?,
    /** What starting a new excluded list gives up, while the model asks whether to. */
    val newExcludedConfirm: TextLine?,
    val map: MapPageState,
    /** The map's territory overlay, as the core gives it, for the map page's territories box. */
    val territory: TerritoryModel,
    /** The streets' save for offline, as the core gives it, for the map page. */
    val streets: StreetsKeepModel,
    /**
     * Some message saying why before Android's dialog was answered NO THANKS, so the button that
     * shows it again takes a tap.
     */
    val skippedMessages: Boolean,
    /** The phone has a cellular radio, so the `phone cell` switch shows. */
    val cellRadio: Boolean,
    /** The sheet about Android's Wi-Fi scan throttling, while it is up. */
    val throttleSheet: ThrottleScreen? = null,
    /** `phone Wi-Fi` and Android's Wi-Fi scan throttling are both on, so the note shows. */
    val throttleNote: Boolean = false,
) {
    /** Whether the way to the device settings page takes a tap: only while a device is there to set. */
    val deviceSettingsOpen: Boolean get() = deviceTitle != null
}

/** Where the throttle sheet sends the operator: the switch's screen, or the way to show it. */
enum class ThrottleScreen {
    /** Developer options show, and hold the switch. */
    DeveloperOptions,

    /** Developer options are hidden: About phone's Build number shows them. */
    AboutPhone,
}

/**
 * What the map page shows of its own: the saved streets, which the phone alone keeps, and the kept
 * area a removal's confirmation asks about and whether its removal runs, since the core holds no
 * removal of its own.
 */
@Immutable
data class MapPageState(
    /** The saved streets' size in bytes, read when the page opens and after a clear; null until then. */
    val saved: Long? = null,
    /** A clear runs, so CLEAR takes no tap. */
    val clearing: Boolean = false,
    /** The kept area REMOVE's confirmation asks about while it is up: its region's id and the core's line. */
    val removeConfirm: StreetsArea? = null,
    /**
     * A removal runs, so REFRESH and every REMOVE take no tap: the core places a keep against the
     * areas the phone last reported, which the removal reports only as it ends.
     */
    val removing: Boolean = false,
)

/** [name]'s saved key, masked, or null when none is saved. */
internal fun KeysShown.masked(name: KeyName): String? =
    when (name) {
        KeyName.WDGWARS -> wdgwars
        KeyName.WIGLE_NAME -> wigleName
        KeyName.WIGLE_TOKEN -> wigleToken
    }
