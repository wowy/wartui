package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.platform.prefs.PhonePrefs

/**
 * Keeps the tile cache in step with the map's preferences: its size and the map's error lines,
 * each time either changes, and the kept street tiles deleted whenever "streets on the map" reads
 * off: when the operator turns it off, and at each start while it is off, so a clear that failed
 * is done at the next. Turning streets on again starts from an empty cache.
 *
 * It runs in the app's scope, not the Map tab's, which may never open. One loop does both, the
 * config first, so a clear that sets MapLibre up sets it up as the operator chose. A map open on
 * the streets when they turn off may still have tiles in flight, which land after this clear, so
 * [racing.deadbear.wartui.ui.map.MapViewModel] clears again once the grid style has loaded.
 */
class MapPrefsWatch(
    prefs: PhonePrefs,
    cache: TileCache,
    scope: CoroutineScope,
) {
    /** The watch's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            var configured: Pair<MapCache, Boolean>? = null
            var streets: Boolean? = null
            prefs.state.filterNotNull().collect { now ->
                val config = now.mapCache to now.mapErrorsLogged
                if (config != configured) {
                    cache.configure(now.mapCache.bytes, now.mapErrorsLogged)
                    configured = config
                }
                if (now.streetsOnMap != streets) {
                    streets = now.streetsOnMap
                    if (!now.streetsOnMap) cache.clear()
                }
            }
        }
}
