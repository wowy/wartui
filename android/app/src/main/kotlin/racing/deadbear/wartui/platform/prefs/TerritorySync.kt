package racing.deadbear.wartui.platform.prefs

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.TerritoryPrefs
import racing.deadbear.wartui.core.WartuiIntent

/**
 * Sends the app core the territory overlay's preferences, which the phone keeps and the core
 * fetches by.
 *
 * It runs in the app's scope rather than the Map tab's ViewModel, which may not exist yet: the
 * Settings tab's `map` page changes them too, and the core holds them for the map's next view.
 * Nothing is sent until the preferences have been read, so the core never fetches on a guess.
 */
class TerritorySync(
    prefs: PhonePrefs,
    core: AppCore,
    scope: CoroutineScope,
) {
    /** The sync's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            prefs.state
                .filterNotNull()
                .map { TerritoryPrefs(it.territoriesShown, it.territoryRefresh) }
                .distinctUntilChanged()
                .collect { territories -> core.send(WartuiIntent.Map(MapIntent.Territories(territories))) }
        }
}
