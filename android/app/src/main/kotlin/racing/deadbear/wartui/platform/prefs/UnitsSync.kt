package racing.deadbear.wartui.platform.prefs

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.WartuiIntent

/**
 * Sends the app core the operator's units, which the phone keeps and Rust words with.
 *
 * It runs in the app's scope rather than the Settings tab's ViewModel, which does not exist until
 * the tab first opens: the Scan tab and the notification word lengths and temperatures from the
 * start. Nothing is sent until the saved preferences have been read, so the core never words a
 * capture in the defaults and then in the operator's units.
 */
class UnitsSync(
    prefs: PhonePrefs,
    core: AppCore,
    scope: CoroutineScope,
) {
    /** The sync's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            prefs.state
                .filterNotNull()
                .map { it.units }
                .distinctUntilChanged()
                .collect { units -> core.send(WartuiIntent.Settings(SettingsIntent.SetUnits(units))) }
        }
}
