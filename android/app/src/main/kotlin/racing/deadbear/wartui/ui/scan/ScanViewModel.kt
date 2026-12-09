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
import racing.deadbear.wartui.core.LocationRemedy
import racing.deadbear.wartui.core.ScanIntent
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.ui.kit.ChannelBar
import java.time.Instant
import java.time.ZoneId
import racing.deadbear.wartui.core.ChannelBar as CoreChannelBar

/**
 * The Scan tab's state, from the app core's model, and its taps, as intents.
 *
 * It adds no rule: what is shown, locked or worded is the model's. The one state of its own is
 * whether the stop confirmation is up, which the core has no part in until the operator answers.
 *
 * Start and Start without a fix ask for location once sent: the capture is placed by the phone's
 * fixes. The wait for a fix is the app core's, so neither holds its intent for the answer. The
 * remedy is the way back after a refusal, so it asks whatever the gate read before.
 *
 * [utcOffsetS] reads the phone's offset from UTC at the tap, which names the capture for its local
 * second; it is injected so the ViewModel needs no clock or `Context` of its own.
 */
class ScanViewModel(
    private val core: AppCore,
    private val gate: PermissionGate,
    private val screens: SystemScreens,
    private val prompter: LocationPrompter,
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
        combine(core.models, confirmingStop, ::scanUiState)
            .stateIn(viewModelScope, SharingStarted.Eagerly, scanUiState(core.models.value, confirmingStop.value))

    fun startWifi() = start(bluetooth = false)

    fun startWifiBt() = start(bluetooth = true)

    fun startWithoutFix() {
        core.send(WartuiIntent.Scan(ScanIntent.StartWithoutFix))
        askForLocation()
    }

    /** What the model offers for a lost location feed: the permission again, or location's settings. */
    fun remedy() {
        when (core.models.value.scan.locationRemedy) {
            LocationRemedy.GRANT -> {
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

            null -> {
                Unit
            }
        }
    }

    /** Ask first: a stop ends the capture. */
    fun stop() {
        confirmingStop.value = true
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
        core.send(WartuiIntent.Scan(ScanIntent.Start(bluetooth, utcOffsetS())))
        askForLocation()
    }

    private fun askForLocation() {
        viewModelScope.launch { prompter.onAction() }
    }
}

private fun scanUiState(
    model: AppModel,
    confirmingStop: Boolean,
): ScanUiState {
    val scan = model.scan
    return when (model.stage) {
        Stage.NO_BRIDGE, Stage.CONNECTING -> {
            ScanUiState.NoBridge(scan.headline)
        }

        Stage.IDLE -> {
            ScanUiState.Idle(scan.headline, scan.position, startLock = scan.canStart, remedy = scan.locationRemedy)
        }

        Stage.WAITING_FOR_FIX -> {
            ScanUiState.FixWait(scan.fixWait?.line, scan.fixWait?.waitedS, scan.locationRemedy, confirmingStop)
        }

        Stage.SCANNING -> {
            val told = scan.faults + scan.notes
            ScanUiState.Scanning(
                headline = scan.headline,
                elapsedS = scan.elapsedS,
                uniqueWifi = scan.uniqueWifi,
                uniqueBluetooth = scan.uniqueBluetooth,
                bars = bars(scan.chart),
                nodesLine = scan.nodesLine,
                first = told.firstOrNull(),
                more = told.drop(1),
                confirmingStop = confirmingStop,
            )
        }

        Stage.STOPPING -> {
            ScanUiState.Stopping
        }

        Stage.SUMMARY -> {
            ScanUiState.Summary(scan.summary?.file, scan.summary?.written, scan.summary?.dropped)
        }
    }
}

/** The chart's bars, each as high as its share of the busiest channel's sightings. */
private fun bars(chart: List<CoreChannelBar>): List<ChannelBar> {
    val most = chart.maxOfOrNull { it.sightings } ?: 0UL
    return chart.map { bar ->
        val height = if (most == 0UL) 0f else (bar.sightings.toDouble() / most.toDouble()).toFloat()
        ChannelBar(bar.channel.toString(), height)
    }
}
