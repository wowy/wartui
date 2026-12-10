package racing.deadbear.wartui.platform.prefs

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.Units
import java.io.IOException

/**
 * [PhonePrefs] kept in [store] between runs.
 *
 * [state] is null until the first read, so a reader that must not guess, the link-drop buzz and
 * the units sent to the app core, waits for the saved values rather than acting on the defaults.
 * A file that cannot be read gives the defaults: the phone's own preferences are worth no refusal
 * to start, unlike `wartui.toml`. A unit stored under a name this build has no case for reads as
 * the default too.
 *
 * DataStore holds one instance per file in a process, until [scope] is cancelled.
 */
class DataStorePhonePrefs(
    private val store: DataStore<Preferences>,
    scope: CoroutineScope,
) : PhonePrefs {
    override val state: StateFlow<PhonePrefsState?> =
        store.data
            .catch { error -> if (error is IOException) emit(emptyPreferences()) else throw error }
            .map(::toState)
            .stateIn(scope, SharingStarted.Eagerly, null)

    override suspend fun update(change: (PhonePrefsState) -> PhonePrefsState) {
        store.edit { saved ->
            val next = change(toState(saved))
            saved[KEEP_SCREEN_ON] = next.keepScreenOn
            saved[VIBRATE_ON_LINK_DROP] = next.vibrateOnLinkDrop
            saved[STREETS_ON_MAP] = next.streetsOnMap
            saved[DISTANCE] = next.units.distance.name
            saved[TEMPERATURE] = next.units.temperature.name
        }
    }

    private companion object {
        val KEEP_SCREEN_ON = booleanPreferencesKey("keep_screen_on")
        val VIBRATE_ON_LINK_DROP = booleanPreferencesKey("vibrate_on_link_drop")
        val STREETS_ON_MAP = booleanPreferencesKey("streets_on_map")
        val DISTANCE = stringPreferencesKey("distance")
        val TEMPERATURE = stringPreferencesKey("temperature")

        fun toState(saved: Preferences): PhonePrefsState {
            val defaults = PhonePrefsState()
            return PhonePrefsState(
                keepScreenOn = saved[KEEP_SCREEN_ON] ?: defaults.keepScreenOn,
                vibrateOnLinkDrop = saved[VIBRATE_ON_LINK_DROP] ?: defaults.vibrateOnLinkDrop,
                streetsOnMap = saved[STREETS_ON_MAP] ?: defaults.streetsOnMap,
                units =
                    Units(
                        distance = Distance.entries.firstOrNull { it.name == saved[DISTANCE] } ?: defaults.units.distance,
                        temperature =
                            Temperature.entries.firstOrNull { it.name == saved[TEMPERATURE] } ?: defaults.units.temperature,
                    ),
            )
        }
    }
}
