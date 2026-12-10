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
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.SettingsGroup
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.SettingsModel
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefsState

/**
 * The Settings tab's state, from the app core's model and the phone's own preferences, and its
 * taps, as intents.
 *
 * The staged edits live in the app core, so leaving the tab or the app loses none of them. This
 * ViewModel keeps two things of its own: which key CLEAR's confirmation asks about, since the core
 * saves a key the moment it hears of it and so holds no confirmation for one, and which list a
 * removal was sent against. A tap the model would refuse, a step on a locked row or past the end
 * of its range, CLEAR on a key not saved, sends nothing.
 *
 * A key's text passes through [setKey] to the core, which saves it at once, and is kept nowhere
 * here. No intent, model or state is logged or turned into a string: the binding's `SetKey` prints
 * its text, and the model's keys print masked.
 *
 * The phone's own preferences take effect at once: APPLY and DISCARD settle the core's staged
 * edits, not these.
 */
class SettingsViewModel(
    private val core: AppCore,
    private val prefs: PhonePrefs,
) : ViewModel() {
    private val clearConfirm = MutableStateFlow<KeyName?>(null)

    val uiState: StateFlow<SettingsUiState> =
        combine(core.models.map { it.settings }.distinctUntilChanged(), prefs.state, clearConfirm, ::settingsUiState)
            .stateIn(
                viewModelScope,
                SharingStarted.Eagerly,
                settingsUiState(core.models.value.settings, prefs.state.value, clearConfirm.value),
            )

    /** The excluded list a removal was sent against, until the model's list changes. */
    private var removalSentOn: List<String>? = null

    init {
        // A change clears it even when the list comes back to the same SSIDs, as a removal and
        // an add of that SSID leave it.
        viewModelScope.launch {
            core.models
                .map { it.settings.excluded }
                .distinctUntilChanged()
                .collect { excluded -> if (excluded != removalSentOn) removalSentOn = null }
        }
    }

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
     * Remove [ssid], the row at [index] as drawn. The core removes whatever sits at [index], so a
     * row that has moved since it was drawn sends nothing, nor does a second removal before the
     * list reflects the first.
     */
    fun removeExcluded(
        index: Int,
        ssid: String,
    ) {
        val excluded = core.models.value.settings.excluded
        if (excluded.getOrNull(index) != ssid || excluded == removalSentOn) return
        removalSentOn = excluded
        send(SettingsIntent.RemoveExcluded(index.toUInt()))
    }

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

    fun setUnits(distance: Distance) = updatePrefs { it.copy(units = it.units.copy(distance = distance)) }

    fun setUnits(temperature: Temperature) = updatePrefs { it.copy(units = it.units.copy(temperature = temperature)) }

    private fun updatePrefs(change: (PhonePrefsState) -> PhonePrefsState) {
        viewModelScope.launch { prefs.update(change) }
    }

    private fun card(row: SettingsRow): RowCard? =
        core.models.value.settings.rows
            .firstOrNull { it.row == row }

    private fun send(intent: SettingsIntent) = core.send(WartuiIntent.Settings(intent))
}

private fun settingsUiState(
    settings: SettingsModel,
    prefs: PhonePrefsState?,
    clearConfirm: KeyName?,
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
        prefs = prefs,
        keys = settings.keys,
        clearConfirm = clearConfirm,
        excluded = settings.excluded,
        excludedRefusal = settings.excludedRefusal,
        dirty = settings.dirty,
        sd = settings.sd,
        canFormatSd = settings.canFormatSd,
        formatConfirm = settings.sdFormat?.line,
    )
}
