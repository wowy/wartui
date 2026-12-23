package racing.deadbear.wartui.source

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Whether the last capture started takes its Bluetooth from the phone. `phone Bluetooth` holds from
 * the next Start, so the switch does not say it for a capture that runs, and the app core's model
 * gives the phone's receivers as worded lines alone.
 *
 * One per process, as the capture is: the Scan tab's ViewModel goes with its activity, and a
 * capture runs on without either.
 */
class CaptureBluetooth {
    private val held = MutableStateFlow(false)

    /** Read it only while a capture runs: a Start the core refused is noted too. */
    val fromPhone: StateFlow<Boolean> = held.asStateFlow()

    /** A capture is started, with its Bluetooth [fromPhone] or not. */
    fun started(fromPhone: Boolean) {
        held.value = fromPhone
    }
}
