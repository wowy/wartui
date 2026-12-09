package racing.deadbear.wartui.ui.settings

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import racing.deadbear.wartui.platform.store.SettingsGate

/**
 * The refused settings' screen: the reset, behind a confirmation, since it sets the operator's
 * file aside and clears their keys. The gate's state replaces the screen once the core starts.
 */
class SettingsRefusedViewModel(
    private val gate: SettingsGate<*>,
) : ViewModel() {
    private val mutableConfirming = MutableStateFlow(false)

    /** The reset under way, so a second confirm before the gate moves on starts none. */
    private var resetting: Job? = null

    /** Whether the reset's confirmation is up. */
    val confirming: StateFlow<Boolean> = mutableConfirming.asStateFlow()

    fun reset() {
        mutableConfirming.value = true
    }

    fun confirmReset() {
        mutableConfirming.value = false
        if (resetting?.isActive == true) return
        resetting = viewModelScope.launch { gate.reset() }
    }

    fun cancelReset() {
        mutableConfirming.value = false
    }
}
