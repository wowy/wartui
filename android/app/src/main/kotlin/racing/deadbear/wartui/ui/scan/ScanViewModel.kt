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
import racing.deadbear.wartui.core.StartLock
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.permissions.of
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.service.serviceTypes
import racing.deadbear.wartui.source.CaptureBluetooth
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
 * Start works with a device or with none, from the phone's own radios, and asks for the same grants
 * either way. The core wants the location before such a start too, but wanting it asks for nothing.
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
 * ALLOW BLUETOOTH is the same way back for `phone Bluetooth`, whose capture records no Bluetooth
 * without the grant. The Device tab offers it only for a connect that failed for want of it, which
 * a link over USB never does. Before a start, with a device or none, the tab offers it while the
 * switch is on and START would not ask, and in a capture while that takes its Bluetooth from the
 * phone ([capture]), since the switch holds from the next Start. Neither offers it while START is
 * still asking, with its message or dialog over the tab.
 *
 * Two rules are its own. The first is the fix wait's remedy while location was never asked. The operator
 * may dismiss the message or the dialog Start showed, or answer NO THANKS, and none of these
 * answers Android: the location feed then reports nothing, so the model offers no remedy, and the
 * wait would leave no way to ask. Starting was the operator's act, so the wait offers the grant.
 * Idle offers none: a remembered device reaches it at launch, with nobody having acted.
 *
 * The second is the remedy with no device. The core has no word on the location before a start
 * there, so it comes from the grant itself, while some START is open: the phone's fixes are all that
 * place such a capture.
 * A grant never asked for offers none, since START asks.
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
    private val capture: CaptureBluetooth,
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

    /** START WIFI + BT is still asking for what its capture uses, Bluetooth included. */
    private val askingBluetooth = MutableStateFlow(false)

    private val phoneBluetooth =
        combine(prefs.state, bluetooth.asks, capture.fromPhone, askingBluetooth) { prefs, startAsks, captured, asking ->
            PhoneBluetooth(prefs?.phoneBluetooth == true, startAsks, captured, asking)
        }

    val uiState: StateFlow<ScanUiState> =
        combine(core.models, gate.state, serviceRefused, confirmingStop, phoneBluetooth, ::scanUiState)
            .stateIn(
                viewModelScope,
                SharingStarted.Eagerly,
                scanUiState(
                    core.models.value,
                    gate.state.value,
                    serviceRefused.value,
                    confirmingStop.value,
                    PhoneBluetooth(switchedOn(), bluetooth.wouldAsk(), capture.fromPhone.value, asking = false),
                ),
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
                allow(AppPermission.Location)
            }

            LocationRemedy.TURN_ON -> {
                screens.locationSettings()
            }

            null -> {}
        }
    }

    /** ALLOW BLUETOOTH, for `phone Bluetooth`. The phone's scan starts by itself once it is granted. */
    fun allowBluetooth() = allow(AppPermission.Bluetooth)

    /** Ask Android for [permission], or open the app's settings where only they grant it. */
    private fun allow(permission: AppPermission) {
        // Refused for good, the system shows no dialog: only the app's settings grant it.
        if (gate.state.value.of(permission) == Grant.DeniedForGood) {
            screens.appSettings()
        } else {
            viewModelScope.launch { gate.request(permission) }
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
        val fromPhone = bluetooth && switchedOn()
        capture.started(fromPhone)
        core.send(WartuiIntent.Scan(ScanIntent.Start(bluetooth, utcOffsetS())))
        ask(phoneBluetooth = fromPhone)
    }

    /** Whether `phone Bluetooth` is on, for the next Start. */
    private fun switchedOn(): Boolean = prefs.state.value?.phoneBluetooth == true

    /** Ask for what the capture uses, one at a time: Bluetooth only where the phone's scans it. */
    private fun ask(phoneBluetooth: Boolean) {
        // Raised before the capture's first model, so ALLOW BLUETOOTH never shows behind the asking.
        if (phoneBluetooth) askingBluetooth.value = true
        viewModelScope.launch {
            prompter.onAction()
            if (phoneBluetooth) {
                bluetooth.onAction()
                askingBluetooth.value = false
            }
            notifications.onAction()
        }
    }
}

/** What decides ALLOW BLUETOOTH beside the grant itself. */
private data class PhoneBluetooth(
    /** `phone Bluetooth` is on, for the next Start. */
    val on: Boolean,
    /** START WIFI + BT would ask for Bluetooth itself. */
    val startAsks: Boolean,
    /** The last capture started takes its Bluetooth from the phone. */
    val captured: Boolean,
    /** START WIFI + BT is asking now. */
    val asking: Boolean,
)

private fun ScanUiState.shownRemedy(): LocationRemedy? =
    when (this) {
        is ScanUiState.NoBridge -> remedy
        is ScanUiState.Idle -> remedy
        is ScanUiState.FixWait -> remedy
        is ScanUiState.Scanning, ScanUiState.Stopping, is ScanUiState.Summary -> null
    }

/** Whether some START takes a tap. */
private fun StartLock.opens(): Boolean = wifi == null || wifiBluetooth == null

/** What the operator can do about the location grant, or null where it is held or START asks for it. */
private fun PermissionState.locationRemedy(): LocationRemedy? =
    when (location) {
        Grant.Granted, Grant.NotAsked -> null
        Grant.Denied, Grant.DeniedForGood -> if (approximate) LocationRemedy.PRECISE else LocationRemedy.GRANT
    }

private fun scanUiState(
    model: AppModel,
    permissions: PermissionState,
    serviceRefused: Boolean,
    confirmingStop: Boolean,
    phoneBluetooth: PhoneBluetooth,
): ScanUiState {
    val scan = model.scan
    val allowable = permissions.bluetooth != Grant.Granted && !phoneBluetooth.asking
    // The model says the run was started with Bluetooth, so a START WIFI capture never offers it.
    val allowInCapture = allowable && scan.scansBluetooth && phoneBluetooth.captured
    val allowBeforeStart = allowable && phoneBluetooth.on && !phoneBluetooth.startAsks
    // Ungranted wins when both hold: it is the one the operator can act on.
    val foregroundOnly =
        when {
            serviceTypes(permissions, model.link.kind, model.stage).isEmpty() -> ForegroundOnly.Ungranted
            serviceRefused -> ForegroundOnly.Refused
            else -> null
        }
    return when (model.stage) {
        Stage.NO_BRIDGE, Stage.CONNECTING -> {
            ScanUiState.NoBridge(
                noDevice = scan.noDevice,
                startLock = scan.startLock,
                remedy = permissions.locationRemedy().takeIf { scan.startLock.opens() },
                allowBluetooth = allowBeforeStart,
            )
        }

        Stage.IDLE, Stage.UPDATING -> {
            ScanUiState.Idle(
                headline = scan.headline,
                position = scan.position,
                startLock = scan.startLock,
                remedy = scan.locationRemedy,
                allowBluetooth = allowBeforeStart,
            )
        }

        Stage.WAITING_FOR_FIX -> {
            val remedy = scan.locationRemedy ?: LocationRemedy.GRANT.takeIf { permissions.location == Grant.NotAsked }
            ScanUiState.FixWait(
                line = scan.fixWait?.line,
                waitedS = scan.fixWait?.waitedS,
                noDevice = scan.noDevice,
                remedy = remedy,
                allowBluetooth = allowInCapture,
                confirmingStop = confirmingStop,
                foregroundOnly = foregroundOnly,
            )
        }

        Stage.SCANNING -> {
            val told = scan.faults + scan.notes
            ScanUiState.Scanning(
                headline = scan.headline,
                elapsedS = scan.elapsedS,
                uniqueWifi = scan.uniqueWifi,
                uniqueBluetooth = scan.uniqueBluetooth.takeIf { scan.scansBluetooth },
                uniqueCells = scan.cells?.unique,
                bars = bars(scan.chart),
                nodesLine = scan.nodesLine,
                noDevice = scan.noDevice,
                sources = scan.sources,
                allowBluetooth = allowInCapture,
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
        ChannelBar(bar.channel.toString(), height, startsBand = bar.startsBand, guide = bar.guide)
    }
}
