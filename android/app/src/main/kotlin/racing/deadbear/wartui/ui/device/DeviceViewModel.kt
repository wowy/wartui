package racing.deadbear.wartui.ui.device

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate

/**
 * The Device tab's taps, until its screen arrives: a real device's link and the simulator, for a
 * debug build. Connect and Simulate lead to a capture, which the phone's location places, so each
 * asks for location once its intent is sent, and never holds the intent for the answer.
 */
class DeviceViewModel(
    private val core: AppCore,
    private val gate: PermissionGate,
    private val prompter: LocationPrompter,
) : ViewModel() {
    /**
     * Ask for Bluetooth, then connect to the device remembered, else the only one nearby. It
     * connects whatever the answer: a refusal reaches the core typed, from the radio stack's own
     * check, as the failure the Device tab will word.
     */
    fun connect() {
        viewModelScope.launch {
            gate.request(AppPermission.Bluetooth)
            core.send(WartuiIntent.Device(DeviceIntent.Connect(bridge = null)))
            prompter.onAction()
        }
    }

    /** Open the simulator with a full carrier's nodes. The phone places a simulated scan too. */
    fun simulate() {
        core.send(WartuiIntent.Device(DeviceIntent.Simulate(SIMULATED_NODES)))
        viewModelScope.launch { prompter.onAction() }
    }

    fun disconnect() = core.send(WartuiIntent.Device(DeviceIntent.Disconnect))

    private companion object {
        const val SIMULATED_NODES: UByte = 14u
    }
}
