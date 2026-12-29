package racing.deadbear.wartui.ui.shell

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.inCaptureWithNoDevice
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Notice
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.ui.kit.Tab

/**
 * What the shell draws on every tab: the link's line, the notice while the core holds one and the
 * operator has not dismissed it, the Device tab's mark while the device settings page has rows
 * staged ([deviceSettingsDirty]), which leaving the tab keeps, and the message saying why location,
 * notifications or Bluetooth are asked while it is up ([explainingLocation],
 * [explainingNotifications], [explainingBluetooth]).
 */
@Immutable
data class ShellUiState(
    val link: TextLine,
    val notice: Notice?,
    val deviceSettingsDirty: Boolean,
    val explainingLocation: Boolean,
    val explainingNotifications: Boolean,
    val explainingBluetooth: Boolean,
)

/**
 * The shell's header, from the app core's model, and the tab the operator opens. The core sets
 * and clears the notice. The core has no intent to dismiss one, so a dismissal is the phone's
 * own: it hides that notice until the core's notice clears or changes. A dismissal names the
 * notice by its id, not its words, so the same words said again show again.
 *
 * A tab opened from outside the shell, as the capture's notification opens Scan, waits in
 * [requested] until the shell has shown it.
 *
 * The messages saying why location, notifications and Bluetooth are asked are [prompter]'s,
 * [notifications]' and [bluetooth]'s. The shell only hosts them, so each shows on whichever tab
 * asked: Start, the Map tab, REFRESH and the Device tab's FIND DEVICES, a tap on a device and TRY
 * AGAIN ask for location, Start and UPDATE for notifications, and the Device tab's three and START
 * WIFI + BT for Bluetooth.
 */
class ShellViewModel(
    core: AppCore,
    private val prompter: LocationPrompter,
    private val notifications: NotificationPrompter,
    private val bluetooth: BluetoothPrompter,
) : ViewModel() {
    /**
     * The tab the app opens on, decided once: Scan with a device up, or in a capture with no device,
     * its summary included, and Device otherwise.
     */
    val startTab: Tab = core.models.value.let { if (it.link.up || it.inCaptureWithNoDevice()) Tab.Scan else Tab.Device }

    /** The id of the notice the operator dismissed, while the core still holds it. */
    private val dismissed = MutableStateFlow<ULong?>(null)

    val uiState: StateFlow<ShellUiState> =
        combine(core.models, dismissed, prompter.explaining, notifications.explaining, bluetooth.explaining, ::shellUiState)
            .stateIn(
                viewModelScope,
                SharingStarted.Eagerly,
                shellUiState(
                    core.models.value,
                    null,
                    prompter.explaining.value,
                    notifications.explaining.value,
                    bluetooth.explaining.value,
                ),
            )

    init {
        // Forgotten once the core's notice clears or changes, so the next notice shows.
        viewModelScope.launch {
            core.models
                .map { it.notice?.id }
                .distinctUntilChanged()
                .collect { id -> dismissed.update { gone -> gone.takeIf { it == id } } }
        }
    }

    private val shownNext = MutableStateFlow<Tab?>(null)

    /** The tab to show next, or null. The shell shows it, then calls [shown]. */
    val requested: StateFlow<Tab?> = shownNext

    /**
     * The operator opened [tab]. The map places the phone on it, so opening it asks for location.
     * The map opens whatever the answer.
     */
    fun opened(tab: Tab) {
        when (tab) {
            Tab.Map -> viewModelScope.launch { prompter.onAction() }
            Tab.Device, Tab.Scan, Tab.Captures, Tab.Settings -> Unit
        }
    }

    /**
     * Show [tab], as a tap outside the shell asks. It asks for nothing: the operator tapped a
     * notification, not the tab.
     */
    fun show(tab: Tab) {
        shownNext.value = tab
    }

    /** The shell has shown [requested]. */
    fun shown() {
        shownNext.value = null
    }

    /** The operator dismissed the notice shown. */
    fun dismissNotice() {
        dismissed.value = uiState.value.notice?.id
    }

    /** CONTINUE on location's message saying why: Android's dialog follows. */
    fun continueLocation() = prompter.proceed()

    /** NO THANKS on location's message saying why: it stays down until Settings shows it again. */
    fun noThanksLocation() = prompter.noThanks()

    /** Location's message swiped away, closed with back or tapped outside: no answer. */
    fun dismissLocation() = prompter.dismissed()

    /** CONTINUE on notifications' message saying why: Android's dialog follows. */
    fun continueNotifications() = notifications.proceed()

    /** NO THANKS on notifications' message saying why: it stays down until Settings shows it again. */
    fun noThanksNotifications() = notifications.noThanks()

    /** Notifications' message swiped away, closed with back or tapped outside: no answer. */
    fun dismissNotifications() = notifications.dismissed()

    /** CONTINUE on Bluetooth's message saying why: Android's dialog follows. */
    fun continueBluetooth() = bluetooth.proceed()

    /** NO THANKS on Bluetooth's message saying why: it stays down until Settings shows it again. */
    fun noThanksBluetooth() = bluetooth.noThanks()

    /** Bluetooth's message swiped away, closed with back or tapped outside: no answer. */
    fun dismissBluetooth() = bluetooth.dismissed()
}

private fun shellUiState(
    model: AppModel,
    dismissed: ULong?,
    explainingLocation: Boolean,
    explainingNotifications: Boolean,
    explainingBluetooth: Boolean,
) = ShellUiState(
    link = model.link.line,
    notice = model.notice?.takeIf { it.id != dismissed },
    deviceSettingsDirty = model.settings.dirty,
    explainingLocation = explainingLocation,
    explainingNotifications = explainingNotifications,
    explainingBluetooth = explainingBluetooth,
)
