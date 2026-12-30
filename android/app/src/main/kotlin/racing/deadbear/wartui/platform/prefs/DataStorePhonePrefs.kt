package racing.deadbear.wartui.platform.prefs

import androidx.datastore.core.DataStore
import androidx.datastore.core.handlers.ReplaceFileCorruptionHandler
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.retryWhen
import kotlinx.coroutines.flow.stateIn
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.Units
import java.io.File
import java.io.IOException
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds

/**
 * The phone's preferences file at [file], read and written on [scope].
 *
 * A file that cannot be parsed is replaced with an empty one, which reads as the defaults: the
 * operator's next change saves again rather than failing on the same bytes for good. The
 * application and the tests both build the store here, so the tests run the app's wiring.
 */
fun phonePrefsStore(
    scope: CoroutineScope,
    file: () -> File,
): DataStore<Preferences> =
    PreferenceDataStoreFactory.create(
        corruptionHandler = ReplaceFileCorruptionHandler { emptyPreferences() },
        scope = scope,
        produceFile = file,
    )

/**
 * [PhonePrefs] kept in [store] between runs.
 *
 * [state] is null until the first read, so a reader that must not guess, the link-drop buzz and
 * the units sent to the app core, waits for the saved values rather than acting on the defaults.
 * A file that cannot be read gives the defaults: unlike the excluded SSIDs, which the app core
 * keeps, no preference here is worth stopping a capture for. The read is tried again, at a growing
 * interval, because a read error ends DataStore's flow, and [state] would hold the defaults for the
 * process otherwise. A unit, a map cache size, a territory refresh age or either keep radius stored
 * under a name this build has no case for reads as the default too.
 *
 * A change that cannot be saved leaves the preference as it was. The log names no value or path.
 *
 * DataStore holds one instance per file in a process, until [scope] is cancelled.
 */
class DataStorePhonePrefs(
    private val store: DataStore<Preferences>,
    scope: CoroutineScope,
    private val log: AppLog,
) : PhonePrefs {
    override val state: StateFlow<PhonePrefsState?> =
        store.data
            .retryWhen { error, attempt ->
                if (error !is IOException) return@retryWhen false
                log.warn("phone preferences could not be read (${error::class.simpleName}); using the defaults")
                emit(emptyPreferences())
                delay(readRetry(attempt))
                true
            }.map(::toState)
            .stateIn(scope, SharingStarted.Eagerly, null)

    override suspend fun update(change: (PhonePrefsState) -> PhonePrefsState) {
        try {
            store.edit { saved ->
                val next = change(toState(saved))
                saved[KEEP_SCREEN_ON] = next.keepScreenOn
                saved[VIBRATE_ON_LINK_DROP] = next.vibrateOnLinkDrop
                saved[STREETS_ON_MAP] = next.streetsOnMap
                saved[DISTANCE] = next.units.distance.name
                saved[TEMPERATURE] = next.units.temperature.name
                saved[MAP_CACHE] = next.mapCache.name
                saved[MAP_ERRORS_LOGGED] = next.mapErrorsLogged
                saved[TERRITORIES_SHOWN] = next.territoriesShown
                saved[TERRITORY_REFRESH] = next.territoryRefresh.name
                saved[KEEP_RADIUS] = next.keepRadius.name
                saved[STREETS_KEEP_RADIUS] = next.streetsKeepRadius.name
                saved[PHONE_WIFI] = next.phoneWifi
                saved[PHONE_BLUETOOTH] = next.phoneBluetooth
                saved[PHONE_CELL] = next.phoneCell
            }
        } catch (error: IOException) {
            log.warn("phone preferences were not saved (${error::class.simpleName})")
        }
    }

    private companion object {
        val FIRST_RETRY = 1.seconds
        val LAST_RETRY = 30.seconds

        /** The wait before read [attempt] is tried again: doubling from [FIRST_RETRY] to [LAST_RETRY]. */
        fun readRetry(attempt: Long): Duration = (FIRST_RETRY * (1 shl attempt.coerceAtMost(5).toInt())).coerceAtMost(LAST_RETRY)

        val KEEP_SCREEN_ON = booleanPreferencesKey("keep_screen_on")
        val VIBRATE_ON_LINK_DROP = booleanPreferencesKey("vibrate_on_link_drop")
        val STREETS_ON_MAP = booleanPreferencesKey("streets_on_map")
        val DISTANCE = stringPreferencesKey("distance")
        val TEMPERATURE = stringPreferencesKey("temperature")
        val MAP_CACHE = stringPreferencesKey("map_cache")
        val MAP_ERRORS_LOGGED = booleanPreferencesKey("map_errors_logged")
        val TERRITORIES_SHOWN = booleanPreferencesKey("territories_shown")
        val TERRITORY_REFRESH = stringPreferencesKey("territory_refresh")
        val KEEP_RADIUS = stringPreferencesKey("keep_radius")
        val STREETS_KEEP_RADIUS = stringPreferencesKey("streets_keep_radius")
        val PHONE_WIFI = booleanPreferencesKey("phone_wifi")
        val PHONE_BLUETOOTH = booleanPreferencesKey("phone_bluetooth")
        val PHONE_CELL = booleanPreferencesKey("phone_cell")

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
                mapCache = MapCache.entries.firstOrNull { it.name == saved[MAP_CACHE] } ?: defaults.mapCache,
                mapErrorsLogged = saved[MAP_ERRORS_LOGGED] ?: defaults.mapErrorsLogged,
                territoriesShown = saved[TERRITORIES_SHOWN] ?: defaults.territoriesShown,
                territoryRefresh =
                    RefreshAge.entries.firstOrNull { it.name == saved[TERRITORY_REFRESH] } ?: defaults.territoryRefresh,
                keepRadius = KeepRadius.entries.firstOrNull { it.name == saved[KEEP_RADIUS] } ?: defaults.keepRadius,
                streetsKeepRadius =
                    KeepRadius.entries.firstOrNull { it.name == saved[STREETS_KEEP_RADIUS] } ?: defaults.streetsKeepRadius,
                phoneWifi = saved[PHONE_WIFI] ?: defaults.phoneWifi,
                phoneBluetooth = saved[PHONE_BLUETOOTH] ?: defaults.phoneBluetooth,
                phoneCell = saved[PHONE_CELL] ?: defaults.phoneCell,
            )
        }
    }
}
