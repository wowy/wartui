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
 * Sends the app core the operator's `phone Wi-Fi` switch, which the phone keeps and the core
 * reads at each capture's start.
 *
 * It runs in the app's scope, as [UnitsSync] does, so a capture started before the Settings tab
 * first opens takes the switch as saved. Nothing is sent until the preferences have been read: a
 * capture started meanwhile runs without the phone's Wi-Fi, which is the core's default.
 */
class PhoneWifiSync(
    prefs: PhonePrefs,
    core: AppCore,
    scope: CoroutineScope,
) {
    /** The sync's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            prefs.state
                .filterNotNull()
                .map { it.phoneWifi }
                .distinctUntilChanged()
                .collect { on -> core.send(WartuiIntent.Settings(SettingsIntent.SetPhoneWifi(on))) }
        }
}
