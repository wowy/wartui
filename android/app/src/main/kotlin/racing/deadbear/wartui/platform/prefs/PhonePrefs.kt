package racing.deadbear.wartui.platform.prefs

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.Units

/** The phone's own preferences, which the app core never stores. */
data class PhonePrefsState(
    val keepScreenOn: Boolean = true,
    val vibrateOnLinkDrop: Boolean = true,
    val streetsOnMap: Boolean = true,
    val units: Units = Units(Distance.METERS, Temperature.CELSIUS),
)

interface PhonePrefs {
    /**
     * Null until the first read, so a reader that must not guess waits for a value. A read that
     * fails gives the defaults, and a later read that succeeds gives the saved values, so a
     * reader can see the defaults before the saved values.
     */
    val state: StateFlow<PhonePrefsState?>

    /** Save [change]. A change that cannot be saved leaves [state] as it was, and does not throw. */
    suspend fun update(change: (PhonePrefsState) -> PhonePrefsState)
}

/** [PhonePrefs] held in memory, at their defaults from the start: nothing is saved, so nothing is read. */
class DefaultPhonePrefs : PhonePrefs {
    private val values = MutableStateFlow(PhonePrefsState())

    override val state: StateFlow<PhonePrefsState?> = values

    override suspend fun update(change: (PhonePrefsState) -> PhonePrefsState) {
        values.update(change)
    }
}
