package racing.deadbear.wartui.platform.prefs

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.WartuiIntent

/**
 * Sends the app core "streets on the map", which the phone keeps: off, the core ends a streets keep
 * and refuses another.
 *
 * It runs in the app's scope, as [TerritorySync] does, and sends nothing until the preferences
 * have been read, so the core never acts on a guess.
 */
class StreetsSync(
    prefs: PhonePrefs,
    core: AppCore,
    scope: CoroutineScope,
) {
    /** The sync's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            prefs.state
                .filterNotNull()
                .map { it.streetsOnMap }
                .distinctUntilChanged()
                .collect { on -> core.send(WartuiIntent.Map(MapIntent.Streets(on))) }
        }
}
