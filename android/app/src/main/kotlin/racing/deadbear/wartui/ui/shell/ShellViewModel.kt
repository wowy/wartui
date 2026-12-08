package racing.deadbear.wartui.ui.shell

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.kit.Tab

/** What the shell draws on every tab: the link's line, and the notice while the core holds one. */
@Immutable
data class ShellUiState(
    val link: TextLine,
    val notice: TextLine?,
)

/** The shell's header, from the app core's model. The core sets and clears the notice. */
class ShellViewModel(
    core: AppCore,
) : ViewModel() {
    /** The tab the app opens on, decided once: Device with no device up, else Scan. */
    val startTab: Tab = if (core.models.value.link.up) Tab.Scan else Tab.Device

    val uiState: StateFlow<ShellUiState> =
        core.models
            .map(::shellUiState)
            .stateIn(viewModelScope, SharingStarted.Eagerly, shellUiState(core.models.value))
}

private fun shellUiState(model: AppModel) = ShellUiState(link = model.link.line, notice = model.notice)
