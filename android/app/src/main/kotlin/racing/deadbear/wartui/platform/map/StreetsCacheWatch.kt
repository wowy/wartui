package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import racing.deadbear.wartui.platform.prefs.PhonePrefs

/**
 * Deletes the kept street tiles whenever "streets on the map" reads off: when the operator turns
 * it off, and at each start while it is off, so a clear that failed is done at the next. Turning
 * streets on again starts from an empty cache.
 *
 * It runs in the app's scope, not the Map tab's, which may never open. A map open on the streets
 * when they turn off may still have tiles in flight, which land after this clear, so
 * [racing.deadbear.wartui.ui.map.MapViewModel] clears again once the grid style has loaded.
 */
class StreetsCacheWatch(
    prefs: PhonePrefs,
    cache: TileCache,
    scope: CoroutineScope,
) {
    /** The watch's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            prefs.state
                .filterNotNull()
                .map { it.streetsOnMap }
                .distinctUntilChanged()
                .filter { on -> !on }
                .collect { cache.clear() }
        }
}
