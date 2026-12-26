package racing.deadbear.wartui.platform.prefs

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.Units

/** The phone's own preferences, which the app core never stores. */
data class PhonePrefsState(
    val keepScreenOn: Boolean = true,
    val vibrateOnLinkDrop: Boolean = true,
    val streetsOnMap: Boolean = true,
    val units: Units = Units(Distance.METERS, Temperature.CELSIUS),
    val mapCache: MapCache = MapCache.Mb100,
    /** MapLibre's error lines in the phone's log, which can name the street tiles that failed. */
    val mapErrorsLogged: Boolean = false,
    /** The map's WDGWars territories, which it asks WDGWars for while on: off until the operator turns them on. */
    val territoriesShown: Boolean = false,
    /** How old a stored territory tile may grow before the map asks for it again. */
    val territoryRefresh: RefreshAge = RefreshAge.THREE_HOURS,
    /** How far around the phone save for offline's REFRESH asks for territories. */
    val keepRadius: KeepRadius = KeepRadius.SMALL,
    /** How far around the phone the streets' save for offline REFRESH fetches the streets. */
    val streetsKeepRadius: KeepRadius = KeepRadius.SMALL,
    /** The phone's own Wi-Fi scans in each capture: off until the operator turns them on. */
    val phoneWifi: Boolean = false,
    /** The phone's Bluetooth in each capture started with Bluetooth: off until the operator turns it on. */
    val phoneBluetooth: Boolean = false,
    /** The cell towers the phone hears in each capture: on until the operator turns them off. */
    val phoneCell: Boolean = true,
)

/**
 * The most street tiles the map keeps on the phone. An operator says "MB" and the label follows;
 * each size is counted in MiB, as MapLibre's cache is.
 */
enum class MapCache(
    val bytes: Long,
) {
    Mb50(50L * MIB),
    Mb100(100L * MIB),
    Mb200(200L * MIB),
}

private const val MIB = 1024L * 1024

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
