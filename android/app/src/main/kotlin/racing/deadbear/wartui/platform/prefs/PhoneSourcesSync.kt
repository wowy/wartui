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
 * Sends the app core the operator's `phone Wi-Fi`, `phone Bluetooth` and `phone cell` switches,
 * which the phone keeps and the core reads at each capture's start. Each is sent when it changes,
 * not when another does.
 *
 * It runs in the app's scope, as [UnitsSync] does, so a capture started before the Settings tab
 * first opens takes the switches as saved. Nothing is sent until the preferences have been read: a
 * capture started meanwhile runs without the phone's radios, which is the core's default.
 */
class PhoneSourcesSync(
    private val prefs: PhonePrefs,
    private val core: AppCore,
    scope: CoroutineScope,
) {
    /** The sync's loops. They end only when their scope is cancelled. */
    val job: Job =
        scope.launch {
            launch { follow(PhonePrefsState::phoneWifi, SettingsIntent::SetPhoneWifi) }
            launch { follow(PhonePrefsState::phoneBluetooth, SettingsIntent::SetPhoneBluetooth) }
            launch { follow(PhonePrefsState::phoneCell, SettingsIntent::SetPhoneCell) }
        }

    private suspend fun follow(
        switch: (PhonePrefsState) -> Boolean,
        intent: (Boolean) -> SettingsIntent,
    ) {
        prefs.state
            .filterNotNull()
            .map(switch)
            .distinctUntilChanged()
            .collect { on -> core.send(WartuiIntent.Settings(intent(on))) }
    }
}
