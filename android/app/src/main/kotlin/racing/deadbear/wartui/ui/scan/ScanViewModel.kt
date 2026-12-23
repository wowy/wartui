package racing.deadbear.wartui.ui.scan

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.LocationRemedy
import racing.deadbear.wartui.core.ScanIntent
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.service.serviceTypes
import racing.deadbear.wartui.ui.kit.ChannelBar
import java.time.Instant
import java.time.ZoneId
import racing.deadbear.wartui.core.ChannelBar as CoreChannelBar

/**
 * The Scan tab's state, from the app core's model, and its taps, as intents.
 *
 * What is shown, locked or worded is the model's. The one state of its own is whether the stop
 * confirmation is up, which the core has no part in until the operator answers.
 *
 * Start and Start without a fix ask for location once sent: the capture is placed by the phone's
 * fixes. The wait for a fix is the app core's, so neither holds its intent for the answer. START
 * WIFI + BT asks for Bluetooth next while `phone Bluetooth` is on ([prefs]), since a phone linked
 * over USB was never asked. Notifications come last: the capture's notification shows only with
 * them. Each waits for the answer before it, so one message or dialog shows at a time. Each
 * prompter says why before Android's dialog, and the capture runs whatever the operator answers to
 * any. The remedy is the way back after a refusal or a NO THANKS, so it asks Android for location
 * whatever the gate read before, with no message: the operator tapped a button that names the
 * permission. It asks for nothing else.
 *
 * The one rule of its own is the fix wait's remedy while location was never asked. The operator
 * may dismiss the message or the dialog Start showed, or answer NO THANKS, and none of these
 * answers Android: the location feed then reports nothing, so the model offers no remedy, and the
 * wait would leave no way to ask. Starting was the operator's act, so the wait offers the grant.
 * Idle offers none: a remembered device reaches it at launch, with nobody having acted.
 *
 * The tab says the scan runs only in the foreground when no grant and no USB link lets the
 * capture's service run, or when [serviceRefused] says Android refused it.
 *
 * The summary's UPLOAD is locked as the capture's own card locks it. This ViewModel sends no upload:
 * the Captures tab's asks for it, and its sheet takes the operator's yes.
 *
 * [utcOffsetS] reads the phone's offset from UTC at the tap, which names the capture for its local
 * second; it is injected so the ViewModel needs no clock or `Context` of its own.
 */
class ScanViewModel(
    private val core: AppCore,
    private val gate: PermissionGate,
    private val screens: SystemScreens,
    private val prompter: LocationPrompter,
    private val bluetooth: BluetoothPrompter,
    private val notifications: NotificationPrompter,
    private val prefs: PhonePrefs,
    serviceRefused: StateFlow<Boolean>,
    private val utcOffsetS: () -> Int = {
        ZoneId
            .systemDefault()
            .rules
            .getOffset(Instant.now())
            .totalSeconds
    },
) : ViewModel() {
    private val confirmingStop = MutableStateFlow(false)

    val uiState: StateFlow<ScanUiState> =
        combine(core.models, gate.state, serviceRefused, confirmingStop, ::scanUiState)
            .stateIn(
                viewModelScope,
                SharingStarted.Eagerly,
                scanUiState(core.models.value, gate.state.value, serviceRefused.value, confirmingStop.value),
            )

    init {
        // A scan can end with the confirmation up: the capture stops itself, or the device goes.
        // The sheet leaves with the stage, so the flag leaves with it. Hiding it in `scanUiState`
        // alone would keep it true, and the next scan would open with the confirmation already
        // up. Every start clears it too, in case this collector has not yet seen the stage move.
        viewModelScope.launch {
            core.models.collect { model ->
                when (model.stage) {
                    Stage.WAITING_FOR_FIX, Stage.SCANNING -> {}

                    Stage.NO_BRIDGE, Stage.CONNECTING, Stage.IDLE, Stage.STOPPING, Stage.SUMMARY, Stage.UPDATING -> {
                        confirmingStop.value = false
                    }
                }
            }
        }
    }

    fun startWifi() = start(bluetooth = false)

    fun startWifiBt() = start(bluetooth = true)

    fun startWithoutFix() {
        confirmingStop.value = false
        core.send(WartuiIntent.Scan(ScanIntent.StartWithoutFix))
        ask(phoneBluetooth = false)
    }

    /**
     * The remedy the tab shows for a lost location feed: the permission again, or location's
     * settings. Precise is the same request: with approximate held, Android's own dialog offers
     * the change to precise.
     */
    fun remedy() {
        when (uiState.value.shownRemedy()) {
            LocationRemedy.GRANT, LocationRemedy.PRECISE -> {
                // Refused for good, the system shows no dialog: only the app's settings grant it.
                if (gate.state.value.location == Grant.DeniedForGood) {
                    screens.appSettings()
                } else {
                    viewModelScope.launch { gate.request(AppPermission.Location) }
                }
            }

            LocationRemedy.TURN_ON -> {
                screens.locationSettings()
            }

            null -> {}
        }
    }

    /**
     * Ask first: a stop ends the capture. The notification's Stop calls this too, and may arrive
     * once no capture runs, when there is nothing to confirm. It reads the core's stage, not
     * [uiState], which lags it: a stop landing in that lag would raise the flag after the stage
     * cleared it.
     */
    fun stop() {
        when (core.models.value.stage) {
            Stage.WAITING_FOR_FIX, Stage.SCANNING -> {
                confirmingStop.value = true
            }

            Stage.NO_BRIDGE, Stage.CONNECTING, Stage.IDLE, Stage.STOPPING, Stage.SUMMARY, Stage.UPDATING -> {}
        }
    }

    fun confirmStop() {
        confirmingStop.value = false
        core.send(WartuiIntent.Scan(ScanIntent.Stop))
    }

    fun cancelStop() {
        confirmingStop.value = false
    }

    fun done() = core.send(WartuiIntent.Scan(ScanIntent.DismissSummary))

    private fun start(bluetooth: Boolean) {
        confirmingStop.value = false
        core.send(WartuiIntent.Scan(ScanIntent.Start(bluetooth, utcOffsetS())))
        ask(phoneBluetooth = bluetooth && prefs.state.value?.phoneBluetooth == true)
    }

    /** Ask for what the capture uses, one at a time: Bluetooth only where the phone's scans it. */
    private fun ask(phoneBluetooth: Boolean) {
        viewModelScope.launch {
            prompter.onAction()
            if (phoneBluetooth) bluetooth.onAction()
            notifications.onAction()
        }
    }
}

private fun ScanUiState.shownRemedy(): LocationRemedy? =
    when (this) {
        is ScanUiState.Idle -> remedy
        is ScanUiState.FixWait -> remedy
        is ScanUiState.NoBridge, is ScanUiState.Scanning, ScanUiState.Stopping, is ScanUiState.Summary -> null
    }

private fun scanUiState(
    model: AppModel,
    permissions: PermissionState,
    serviceRefused: Boolean,
    confirmingStop: Boolean,
): ScanUiState {
    val scan = model.scan
    // Ungranted wins when both hold: it is the one the operator can act on.
    val foregroundOnly =
        when {
            serviceTypes(permissions, model.link.kind, model.stage).isEmpty() -> ForegroundOnly.Ungranted
            serviceRefused -> ForegroundOnly.Refused
            else -> null
        }
    return when (model.stage) {
        Stage.NO_BRIDGE, Stage.CONNECTING -> {
            ScanUiState.NoBridge(scan.headline)
        }

        Stage.IDLE, Stage.UPDATING -> {
            ScanUiState.Idle(scan.headline, scan.position, startLock = scan.canStart, remedy = scan.locationRemedy)
        }

        Stage.WAITING_FOR_FIX -> {
            val remedy = scan.locationRemedy ?: LocationRemedy.GRANT.takeIf { permissions.location == Grant.NotAsked }
            ScanUiState.FixWait(scan.fixWait?.line, scan.fixWait?.waitedS, remedy, confirmingStop, foregroundOnly)
        }

        Stage.SCANNING -> {
            val told = scan.faults + scan.notes
            ScanUiState.Scanning(
                headline = scan.headline,
                elapsedS = scan.elapsedS,
                uniqueWifi = scan.uniqueWifi,
                uniqueBluetooth = scan.uniqueBluetooth.takeIf { scan.scansBluetooth },
                bars = bars(scan.chart),
                nodesLine = scan.nodesLine,
                sources = scan.sources,
                first = told.firstOrNull(),
                more = told.drop(1),
                confirmingStop = confirmingStop,
                foregroundOnly = foregroundOnly,
            )
        }

        Stage.STOPPING -> {
            ScanUiState.Stopping
        }

        Stage.SUMMARY -> {
            ScanUiState.Summary(scan.summary?.let { SummaryReport(it, upload(it.file, model.captures.rows)) })
        }
    }
}

/** Whether [capture] can be uploaded, from its own card among [cards]. */
private fun upload(
    capture: String,
    cards: List<CaptureCard>,
): SummaryUpload {
    val card = cards.firstOrNull { it.capture == capture } ?: return SummaryUpload.Unlisted
    return card.can.upload?.let { SummaryUpload.Locked(it) } ?: SummaryUpload.Open
}

/** The chart's bars, each as high as its share of the busiest channel's sightings. */
private fun bars(chart: List<CoreChannelBar>): List<ChannelBar> {
    val most = chart.maxOfOrNull { it.sightings } ?: 0UL
    return chart.map { bar ->
        val height = if (most == 0UL) 0f else (bar.sightings.toDouble() / most.toDouble()).toFloat()
        ChannelBar(bar.channel.toString(), height)
    }
}
