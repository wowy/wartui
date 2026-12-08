package racing.deadbear.wartui.ui.device

import androidx.lifecycle.ViewModel
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.WartuiIntent

/** The Device tab's taps, until its screen arrives: the simulator, for a debug build. */
class DeviceViewModel(
    private val core: AppCore,
) : ViewModel() {
    /** Open the simulator with a full carrier's nodes. */
    fun simulate() = core.send(WartuiIntent.Device(DeviceIntent.Simulate(SIMULATED_NODES)))

    fun disconnect() = core.send(WartuiIntent.Device(DeviceIntent.Disconnect))

    private companion object {
        const val SIMULATED_NODES: UByte = 14u
    }
}
