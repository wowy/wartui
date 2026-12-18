package racing.deadbear.wartui.ui.settings

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.SettingsGroup
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.SettingsModel
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.StreetsKeepModel
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.map.StreetsKeeper
import racing.deadbear.wartui.platform.map.TileCache
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.SkippedMessages
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.source.ScanThrottle

/**
 * The Settings tab's state, from the app core's model and the phone's own preferences, and its
 * taps, as intents.
 *
 * The staged edits live in the app core, so leaving the tab or the app loses none of them. This
 * ViewModel keeps one thing of its own: which key CLEAR's confirmation asks about, since the core
 * saves a key the moment it hears of it and so holds no confirmation for one. A tap the model
 * would refuse, a step on a locked row or past the end of its range, CLEAR on a key not saved,
 * sends nothing.
 *
 * A key's text passes through [setKey] to the core, which saves it at once, and is kept nowhere
 * here. No intent, model or state is logged or turned into a string: the binding's `SetKey` prints
 * its text, and the model's keys print masked.
 *
 * The phone's own preferences take effect at once: APPLY and DISCARD settle the core's staged
 * edits, not these. The saved streets are the phone's too: the map page reads their size from
 * [tiles], which no model carries, and its CLEAR deletes them with no notice of the tab's own.
 * The page also asks [keeper] to read what the phone holds of the kept streets, which the core
 * words in the streets model.
 * The territory overlay's switch and refresh after are phone preferences too, which
 * [racing.deadbear.wartui.platform.prefs.TerritorySync] sends on; the page draws the core's
 * territory model. Keep for offline's radius is one as well, but rides its REFRESH's intent
 * rather than the overlay's preferences, so [refreshKept] reads it here. The streets' keep for
 * offline has a radius of its own, which [refreshKeptStreets] reads the same way.
 *
 * Each REFRESH centers on the phone's position, which with no device is the phone's own fix. The
 * core wants location while either keep for offline is on screen ([keepShown],
 * [streetsKeepShown]), and REFRESH asks the [prompter], since a phone never asked feeds no fix.
 * The keep is sent whatever the answer.
 *
 * The messages saying why before Android's permission dialogs are the phone's too: a NO THANKS on
 * one holds in [skipped] until [showSkippedMessages] clears them all.
 *
 * `phone Wi-Fi` is a phone preference too. Android's Wi-Fi scan throttle, which [throttle] reads,
 * holds its scans to about one every 30 s, and only the operator can turn it off, in Developer
 * options. So turning the switch on while it holds raises a sheet that leads there through
 * [screens], and a note stays under the switch while both are on. Android says nothing when the
 * throttle changes, so it is read again as the tab resumes ([onResume]): the note clears on the
 * way back from Developer options.
 */
class SettingsViewModel(
    private val core: AppCore,
    private val prefs: PhonePrefs,
    private val tiles: TileCache,
    private val keeper: StreetsKeeper,
    private val prompter: LocationPrompter,
    private val skipped: SkippedMessages,
    private val throttle: ScanThrottle,
    private val screens: SystemScreens,
) : ViewModel() {
    private val clearConfirm = MutableStateFlow<KeyName?>(null)

    private val wifi = MutableStateFlow(WifiThrottle(throttled = throttle.throttled()))

    private val mapPage = MutableStateFlow(MapPageState())

    val uiState: StateFlow<SettingsUiState> =
        combine(
            core.models.map { it.settings }.distinctUntilChanged(),
            combine(prefs.state, skipped.skipped, wifi, ::PhoneOwn),
            clearConfirm,
            mapPage,
            core.models.map { it.map.territory to it.map.streets }.distinctUntilChanged(),
            ::settingsUiState,
        ).stateIn(
            viewModelScope,
            SharingStarted.Eagerly,
            settingsUiState(
                core.models.value.settings,
                PhoneOwn(prefs.state.value, skipped.skipped.value, wifi.value),
                clearConfirm.value,
                mapPage.value,
                core.models.value.map.territory to core.models.value.map.streets,
            ),
        )

    /** Step [row] by [delta], while the model has it unlocked and able to move that way. */
    fun nudge(
        row: SettingsRow,
        delta: Byte,
    ) {
        val card = card(row) ?: return
        val moves =
            when {
                delta < 0 -> card.canStepDown
                delta > 0 -> card.canStepUp
                else -> false
            }
        if (card.lock == null && moves) send(SettingsIntent.Step(row, delta))
    }

    /** Flip the switch [row], unless the model locks it. */
    fun toggle(row: SettingsRow) {
        val card = card(row) ?: return
        if (card.lock == null) send(SettingsIntent.Step(row, 1))
    }

    /** Save [key] as [text]. Blank text sends nothing: the core reads empty text as a clear. */
    fun setKey(
        key: KeyName,
        text: String,
    ) {
        if (text.isNotBlank()) send(SettingsIntent.SetKey(key, text))
    }

    /** Ask to clear [key], while one is saved. Nothing is cleared until [confirmClear]. */
    fun askClear(key: KeyName) {
        val keys = core.models.value.settings.keys
        if (keys.masked(key) != null) clearConfirm.value = key
    }

    /** The operator's yes: clear the key the confirmation asks about. */
    fun confirmClear() {
        val key = clearConfirm.value ?: return
        send(SettingsIntent.SetKey(key, ""))
        clearConfirm.value = null
    }

    /** No, or the sheet swiped away. */
    fun cancelClear() {
        clearConfirm.value = null
    }

    fun addExcluded(text: String) = send(SettingsIntent.AddExcluded(text))

    /**
     * Remove [ssid]. Each tap sends: the core removes by name, so a second tap before the list
     * reflects the first matches nothing, and a removal the core refuses can be tapped again.
     */
    fun removeExcluded(ssid: String) = send(SettingsIntent.RemoveExcluded(ssid))

    fun apply() = send(SettingsIntent.Apply)

    fun discard() = send(SettingsIntent.Discard)

    /** Ask to format the card. The model's confirmation follows; nothing is erased until its yes. */
    fun formatSd() = send(SettingsIntent.FormatSd)

    /** The operator's yes, for the confirmation the model holds now. */
    fun confirmFormat() {
        val ticket =
            core.models.value.settings.sdFormat
                ?.ticket ?: return
        send(SettingsIntent.ConfirmFormatSd(ticket))
    }

    /** No, or the sheet swiped away. */
    fun cancelFormat() = send(SettingsIntent.CancelFormatSd)

    fun setKeepScreenOn(on: Boolean) = updatePrefs { it.copy(keepScreenOn = on) }

    fun setVibrate(on: Boolean) = updatePrefs { it.copy(vibrateOnLinkDrop = on) }

    fun setStreets(on: Boolean) = updatePrefs { it.copy(streetsOnMap = on) }

    /**
     * Save `phone Wi-Fi`. Turning it on while Android throttles the scans raises the sheet, which
     * leads to Developer options, or to About phone while they are hidden.
     */
    fun setPhoneWifi(on: Boolean) {
        updatePrefs { it.copy(phoneWifi = on) }
        if (!on) {
            wifi.update { it.copy(sheet = null) }
            return
        }
        val throttled = throttle.throttled()
        val sheet =
            when {
                !throttled -> null
                throttle.developerOptionsOn() -> ThrottleScreen.DeveloperOptions
                else -> ThrottleScreen.AboutPhone
            }
        wifi.value = WifiThrottle(throttled = throttled, sheet = sheet)
    }

    /** The sheet's button: the screen it names. The sheet closes. */
    fun openThrottleScreen() {
        val sheet = wifi.value.sheet ?: return
        wifi.update { it.copy(sheet = null) }
        when (sheet) {
            ThrottleScreen.DeveloperOptions -> screens.developerOptions()
            ThrottleScreen.AboutPhone -> screens.aboutPhone()
        }
    }

    /** NOT NOW, or the sheet swiped away: it closes, and the switch stays on. */
    fun closeThrottleSheet() = wifi.update { it.copy(sheet = null) }

    /** The tab resumed: the throttle may have changed in Developer options meanwhile. */
    fun onResume() {
        val throttled = throttle.throttled()
        wifi.update { it.copy(throttled = throttled) }
    }

    fun setUnits(distance: Distance) = updatePrefs { it.copy(units = it.units.copy(distance = distance)) }

    fun setUnits(temperature: Temperature) = updatePrefs { it.copy(units = it.units.copy(temperature = temperature)) }

    fun setMapCache(size: MapCache) = updatePrefs { it.copy(mapCache = size) }

    fun setMapErrors(on: Boolean) = updatePrefs { it.copy(mapErrorsLogged = on) }

    fun setTerritories(on: Boolean) = updatePrefs { it.copy(territoriesShown = on) }

    fun setTerritoryRefresh(age: RefreshAge) = updatePrefs { it.copy(territoryRefresh = age) }

    /** End the running territory fetch. A tap once it has ended sends nothing. */
    fun cancelTerritoryFetch() {
        if (core.models.value.map.territory.state == TerritoryState.FETCHING) {
            core.send(WartuiIntent.Map(MapIntent.CancelTerritories))
        }
    }

    fun setKeepRadius(radius: KeepRadius) = updatePrefs { it.copy(keepRadius = radius) }

    /**
     * Keep for offline's REFRESH: keep the territories within the saved radius of the phone. Before
     * the saved preferences are read it sends nothing, since the radius shown is only the default.
     */
    fun refreshKept() {
        val radius = prefs.state.value?.keepRadius ?: return
        viewModelScope.launch { prompter.onAction() }
        core.send(WartuiIntent.Map(MapIntent.KeepOffline(radius)))
    }

    /** Keep for offline came on screen: the core wants the phone's location while it shows. */
    fun keepShown() = core.send(WartuiIntent.Map(MapIntent.KeepShown(true)))

    /** Keep for offline left the screen. */
    fun keepHidden() = core.send(WartuiIntent.Map(MapIntent.KeepShown(false)))

    /** End the running keep. A tap once it has ended sends nothing. */
    fun cancelKeep() {
        if (core.models.value.map.territory.keepProgress != null) {
            core.send(WartuiIntent.Map(MapIntent.CancelKeepOffline))
        }
    }

    fun setStreetsKeepRadius(radius: KeepRadius) = updatePrefs { it.copy(streetsKeepRadius = radius) }

    /**
     * The streets' keep for offline REFRESH: keep the streets within the saved radius of the phone.
     * Before the saved preferences are read it sends nothing, since the radius shown is only the
     * default.
     */
    fun refreshKeptStreets() {
        val radius = prefs.state.value?.streetsKeepRadius ?: return
        viewModelScope.launch { prompter.onAction() }
        core.send(WartuiIntent.Map(MapIntent.KeepStreets(radius)))
    }

    /** End the running streets keep. A tap once it has ended sends nothing. */
    fun cancelKeepStreets() {
        if (core.models.value.map.streets.progress != null) {
            core.send(WartuiIntent.Map(MapIntent.CancelKeepStreets))
        }
    }

    /** The streets' keep for offline came on screen: the core wants the phone's location while it shows. */
    fun streetsKeepShown() = core.send(WartuiIntent.Map(MapIntent.StreetsKeepShown(true)))

    /** The streets' keep for offline left the screen. */
    fun streetsKeepHidden() = core.send(WartuiIntent.Map(MapIntent.StreetsKeepShown(false)))

    /** The map page opened: read the saved streets' size, and what the phone holds of the kept ones. */
    fun openedMap() {
        viewModelScope.launch {
            val saved = tiles.bytes()
            mapPage.update { it.copy(saved = saved) }
            keeper.refreshHeld()
        }
    }

    /**
     * Delete the saved and kept streets, then read their size again. A tap while a clear runs does
     * nothing. A streets keep that runs is canceled first, so the core ends it as canceled: the
     * clear stops its download, which reports no end.
     */
    fun clearMap() {
        if (mapPage.value.clearing) return
        if (core.models.value.map.streets.progress != null) {
            core.send(WartuiIntent.Map(MapIntent.CancelKeepStreets))
        }
        mapPage.update { it.copy(clearing = true) }
        viewModelScope.launch {
            try {
                tiles.clear()
                val saved = tiles.bytes()
                mapPage.update { it.copy(saved = saved) }
            } finally {
                mapPage.update { it.copy(clearing = false) }
            }
        }
    }

    /** Every message answered NO THANKS shows again at its next action. */
    fun showSkippedMessages() = skipped.showAll()

    private fun updatePrefs(change: (PhonePrefsState) -> PhonePrefsState) {
        viewModelScope.launch { prefs.update(change) }
    }

    private fun card(row: SettingsRow): RowCard? =
        core.models.value.settings.rows
            .firstOrNull { it.row == row }

    private fun send(intent: SettingsIntent) = core.send(WartuiIntent.Settings(intent))
}

/**
 * What the phone keeps of its own: its preferences, the messages answered NO THANKS, and Android's
 * Wi-Fi scan throttle.
 */
private data class PhoneOwn(
    val prefs: PhonePrefsState?,
    val skipped: Set<AppPermission>,
    val wifi: WifiThrottle,
)

/** Android's Wi-Fi scan throttle as last read, and the sheet about it while it is up. */
private data class WifiThrottle(
    val throttled: Boolean,
    val sheet: ThrottleScreen? = null,
)

private fun settingsUiState(
    settings: SettingsModel,
    own: PhoneOwn,
    clearConfirm: KeyName?,
    map: MapPageState,
    keeps: Pair<TerritoryModel, StreetsKeepModel>,
): SettingsUiState {
    val (phone, device) =
        settings.rows.partition { card ->
            when (card.group) {
                SettingsGroup.PHONE -> true
                SettingsGroup.BRIDGE -> false
            }
        }
    return SettingsUiState(
        phoneRows = phone,
        deviceRows = device,
        deviceTitle = settings.bridgeTitle,
        prefs = own.prefs,
        keys = settings.keys,
        clearConfirm = clearConfirm,
        excluded = settings.excluded,
        excludedRefusal = settings.excludedRefusal,
        dirty = settings.dirty,
        sd = settings.sd,
        canFormatSd = settings.canFormatSd,
        formatConfirm = settings.sdFormat?.line,
        map = map,
        territory = keeps.first,
        streets = keeps.second,
        skippedMessages = own.skipped.isNotEmpty(),
        throttleSheet = own.wifi.sheet,
        throttleNote = own.prefs?.phoneWifi == true && own.wifi.throttled,
    )
}
