package racing.deadbear.wartui.ui.shell

import androidx.compose.runtime.Immutable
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
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.ui.kit.Tab

/**
 * What the shell draws on every tab: the link's line, the notice while the core holds one and the
 * operator has not dismissed it, and the Settings tab's mark while it has edits staged ([settingsDirty]), which leaving the tab
 * keeps.
 */
@Immutable
data class ShellUiState(
    val link: TextLine,
    val notice: TextLine?,
    val settingsDirty: Boolean,
)

/**
 * The shell's header, from the app core's model, and the tab the operator opens. The core sets
 * and clears the notice. The core has no intent to dismiss one, so a dismissal is the phone's
 * own: it hides that notice until the core's notice clears or changes.
 *
 * A tab opened from outside the shell, as the capture's notification opens Scan, waits in
 * [requested] until the shell has shown it.
 */
class ShellViewModel(
    core: AppCore,
    private val prompter: LocationPrompter,
) : ViewModel() {
    /** The tab the app opens on, decided once: Device with no device up, else Scan. */
    val startTab: Tab = if (core.models.value.link.up) Tab.Scan else Tab.Device

    /** The notice the operator dismissed, while the core still holds it. */
    private val dismissed = MutableStateFlow<TextLine?>(null)

    val uiState: StateFlow<ShellUiState> =
        combine(core.models, dismissed, ::shellUiState)
            .stateIn(viewModelScope, SharingStarted.Eagerly, shellUiState(core.models.value, null))

    init {
        // Forgotten once the core's notice clears or changes, so the next notice shows, and the
        // same text again after a clear.
        viewModelScope.launch {
            core.models
                .map { it.notice }
                .distinctUntilChanged()
                .collect { notice -> dismissed.update { gone -> gone.takeIf { it == notice } } }
        }
    }

    private val shownNext = MutableStateFlow<Tab?>(null)

    /** The tab to show next, or null. The shell shows it, then calls [shown]. */
    val requested: StateFlow<Tab?> = shownNext

    /** The operator opened [tab]. The map places the phone on it, so opening it asks for location. */
    fun opened(tab: Tab) {
        when (tab) {
            Tab.Map -> viewModelScope.launch { prompter.onAction() }
            Tab.Device, Tab.Scan, Tab.Captures, Tab.Settings -> Unit
        }
    }

    /**
     * Show [tab], as a tap outside the shell asks. It asks for nothing: the operator tapped a
     * notification, not the tab.
     */
    fun show(tab: Tab) {
        shownNext.value = tab
    }

    /** The shell has shown [requested]. */
    fun shown() {
        shownNext.value = null
    }

    /** The operator dismissed the notice shown. */
    fun dismissNotice() {
        dismissed.value = uiState.value.notice
    }
}

private fun shellUiState(
    model: AppModel,
    dismissed: TextLine?,
) = ShellUiState(
    link = model.link.line,
    notice = model.notice.takeIf { it != dismissed },
    settingsDirty = model.settings.dirty,
)
