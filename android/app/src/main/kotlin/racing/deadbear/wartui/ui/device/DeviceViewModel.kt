package racing.deadbear.wartui.ui.device

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import racing.deadbear.wartui.BuildConfig
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.DeviceModel
import racing.deadbear.wartui.core.NodeCard
import racing.deadbear.wartui.core.Problem
import racing.deadbear.wartui.core.Remedy
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.SystemScreens

/**
 * The Device tab's state, from the app core's model, and its taps, as intents.
 *
 * What is shown, locked or worded is the model's. The ViewModel's own state is which tile is
 * picked, whether the receiver's sky is open, and which confirmation is up: the core has no part
 * in them until the operator acts.
 *
 * Only an operator's action asks for a permission. FIND DEVICES, a tap on a device and a retry
 * ask for Bluetooth while it was never asked, then send their intent whatever the answer: a
 * refusal comes back as the model's problem, which offers ALLOW BLUETOOTH. Nothing here asks for
 * location, which waits for Start or the Map tab (`LocationPrompter`), and SIMULATE asks nothing.
 * Nothing is sent at construction either: the core connects a remembered device itself.
 *
 * Bluetooth turning granted while the problem asks for it retries, whether ALLOW BLUETOOTH's
 * prompt granted it or the operator did in Android's settings, which the app learns only on
 * return. That watch asks for nothing, so it keeps the rule above. It is ALLOW BLUETOOTH's only
 * retry, so a grant sends one intent.
 *
 * [debug] shows SIMULATE: a simulated capture is test data, so a release build offers none.
 */
class DeviceViewModel(
    private val core: AppCore,
    private val gate: PermissionGate,
    private val screens: SystemScreens,
    private val debug: Boolean = BuildConfig.DEBUG,
) : ViewModel() {
    private val local = MutableStateFlow(Local())

    val uiState: StateFlow<DeviceUiState> =
        combine(core.models, local) { model, local -> deviceUiState(model, local, debug) }
            .stateIn(
                viewModelScope,
                SharingStarted.Eagerly,
                deviceUiState(core.models.value, local.value, debug),
            )

    init {
        // A pick or a confirmation outlives no node and no line it names, and a power-cycle
        // confirmation closes when the model locks its node.
        viewModelScope.launch {
            core.models.collect { model -> local.update { it.forgetGone(model.device) } }
        }
        // Only a change counts: the first value is the grant the tab opened with.
        viewModelScope.launch {
            gate.state
                .map { it.bluetooth }
                .distinctUntilChanged()
                .drop(1)
                .filter { it == Grant.Granted }
                .collect {
                    val problem = core.models.value.device.connect.problem
                    if (problem?.remedy == Remedy.GRANT_BLUETOOTH) retry(problem.bridge)
                }
        }
    }

    fun find() {
        viewModelScope.launch {
            askBluetoothIfNeverAsked()
            send(DeviceIntent.FindBridges)
        }
    }

    /** Connect to the nearby device keyed [key]. */
    fun pick(key: String) {
        viewModelScope.launch {
            askBluetoothIfNeverAsked()
            send(DeviceIntent.Connect(key))
        }
    }

    /** What [button] of the problem's remedy does. A retry goes to the device the problem names. */
    fun remedy(button: RemedyButton) {
        val connect = core.models.value.device.connect
        val bridge = connect.problem?.bridge
        when (button) {
            RemedyButton.TurnOn -> {
                viewModelScope.launch { if (screens.enableBluetooth()) retry(bridge) }
            }

            RemedyButton.Allow -> {
                when (gate.state.value.bluetooth) {
                    // Granted already, no change comes for the watch in init to retry on.
                    Grant.Granted -> viewModelScope.launch { retry(bridge) }

                    // A grant turns the gate's state, and the watch in init retries.
                    Grant.NotAsked, Grant.Denied -> viewModelScope.launch { gate.request(AppPermission.Bluetooth) }

                    // Refused for good, the system shows no dialog: only the app's settings grant it.
                    Grant.DeniedForGood -> screens.appSettings()
                }
            }

            RemedyButton.TryAgain -> {
                viewModelScope.launch { retry(bridge) }
            }

            RemedyButton.BluetoothSettings -> {
                screens.bluetoothSettings()
            }
        }
    }

    /** Leave the ready wait. */
    fun cancel() = send(DeviceIntent.Disconnect)

    /** Ask first while the model says what a disconnect would end. */
    fun disconnect() {
        if (core.models.value.device.disconnectConfirm != null) {
            local.update { it.copy(asked = Asked.Disconnect) }
        } else {
            send(DeviceIntent.Disconnect)
        }
    }

    fun confirmDisconnect() {
        if (local.value.asked != Asked.Disconnect) return
        local.update { it.copy(asked = null) }
        send(DeviceIntent.Disconnect)
    }

    fun openPairing() = send(DeviceIntent.OpenPairing)

    /** Pick the node in [slot], whose card shows under the grid. */
    fun pickTile(slot: UByte) {
        local.update { it.copy(picked = slot) }
    }

    /** Ask first: the picked node goes off. */
    fun powerCycle() {
        val slot = local.value.picked ?: return
        val nodes = core.models.value.device.nodes
        val node = nodes.firstOrNull { it.slot == slot } ?: return
        if (node.powerCycleLock == null) local.update { it.copy(asked = Asked.PowerCycle(slot)) }
    }

    fun confirmPowerCycle() {
        val asked = local.value.asked as? Asked.PowerCycle ?: return
        local.update { it.copy(asked = null) }
        // The node may have gone or locked since the ask, before the model's update reached it.
        val node =
            core.models.value.device.nodes
                .firstOrNull { it.slot == asked.slot }
        if (node != null && node.powerCycleLock == null) send(DeviceIntent.PowerCycle(asked.slot))
    }

    /** Answer no to the confirmation that is up. */
    fun cancelConfirm() {
        local.update { it.copy(asked = null) }
    }

    /** Open the simulator with a full device's nodes. */
    fun simulate() = send(DeviceIntent.Simulate(SIMULATED_NODES))

    fun showSky(open: Boolean) {
        local.update { it.copy(skyOpen = open) }
        send(DeviceIntent.ShowSky(open))
    }

    /** The tab is left or the app goes to the background: the sky is off screen. */
    fun hidden() {
        if (!local.value.skyOpen) return
        local.update { it.copy(skyOpen = false) }
        send(DeviceIntent.ShowSky(false))
    }

    private suspend fun retry(bridge: String?) {
        askBluetoothIfNeverAsked()
        send(bridge?.let { DeviceIntent.Connect(it) } ?: DeviceIntent.FindBridges)
    }

    private suspend fun askBluetoothIfNeverAsked() {
        if (gate.state.value.bluetooth == Grant.NotAsked) gate.request(AppPermission.Bluetooth)
    }

    private fun send(intent: DeviceIntent) = core.send(WartuiIntent.Device(intent))

    private companion object {
        const val SIMULATED_NODES: UByte = 14u
    }
}

/**
 * The buttons a problem with [remedy] offers on the Finding screen, which names [bridge] or no
 * device. With none named, TRY AGAIN is a survey, which FIND DEVICES beside it already is.
 */
internal fun findingButtons(
    remedy: Remedy,
    bridge: String?,
): List<RemedyButton> = remedyButtons(remedy).filterNot { it == RemedyButton.TryAgain && bridge == null }

/** The buttons [remedy] offers. A new remedy fails to compile here until the tab draws it. */
fun remedyButtons(remedy: Remedy): List<RemedyButton> =
    when (remedy) {
        Remedy.TURN_BLUETOOTH_ON -> listOf(RemedyButton.TurnOn)
        Remedy.GRANT_BLUETOOTH -> listOf(RemedyButton.Allow)
        Remedy.RETRY -> listOf(RemedyButton.TryAgain)
        Remedy.ACCEPT_PAIRING -> emptyList()
        Remedy.POWER_CYCLE_BRIDGE -> listOf(RemedyButton.TryAgain, RemedyButton.BluetoothSettings)
        Remedy.FORGET_IN_SYSTEM_SETTINGS -> listOf(RemedyButton.BluetoothSettings)
        Remedy.UPDATE_BRIDGE, Remedy.UPDATE_APP, Remedy.WAIT -> emptyList()
    }

/** The ViewModel's own state. */
private data class Local(
    val picked: UByte? = null,
    val skyOpen: Boolean = false,
    val asked: Asked? = null,
)

/** The confirmation asked for, by what it acts on. */
private sealed interface Asked {
    data class PowerCycle(
        val slot: UByte,
    ) : Asked

    data object Disconnect : Asked
}

private fun Local.forgetGone(device: DeviceModel): Local {
    val present = { slot: UByte -> device.nodes.any { it.slot == slot } }
    val unlocked = { slot: UByte -> device.nodes.any { it.slot == slot && it.powerCycleLock == null } }
    val asked =
        when (asked) {
            is Asked.PowerCycle -> asked.takeIf { unlocked(it.slot) }
            Asked.Disconnect -> asked.takeIf { device.disconnectConfirm != null }
            null -> null
        }
    return copy(picked = picked?.takeIf(present), asked = asked)
}

private fun deviceUiState(
    model: AppModel,
    local: Local,
    debug: Boolean,
): DeviceUiState {
    val device = model.device
    val connect = device.connect
    return when (model.stage) {
        Stage.NO_BRIDGE -> {
            val locked = connect.searching || connect.retryInS != null
            DeviceUiState.Finding(
                nearby = connect.nearby,
                searched = connect.searched,
                searching = connect.searching,
                retryInS = connect.retryInS,
                locked = locked,
                problem =
                    connect.problem?.let { problem ->
                        problem.shown(connect.retryInS, locked, findingButtons(problem.remedy, problem.bridge))
                    },
                showSimulate = debug,
            )
        }

        Stage.CONNECTING -> {
            val problem = connect.problem?.shown(connect.retryInS, locked = connect.retryInS != null)
            DeviceUiState.Connecting(connect.progress, problem)
        }

        Stage.IDLE, Stage.WAITING_FOR_FIX, Stage.SCANNING, Stage.STOPPING, Stage.SUMMARY -> {
            val node = { slot: UByte? -> device.nodes.firstOrNull { it.slot == slot } }
            DeviceUiState.Connected(
                card = device.bridge,
                nodesLine = device.nodesLine,
                tiles = tiles(device),
                picked = node(local.picked),
                receiver = device.receiver,
                skyOpen = local.skyOpen,
                faults = device.faults,
                notes = device.notes,
                confirming =
                    when (val asked = local.asked) {
                        is Asked.PowerCycle -> node(asked.slot)?.let { Confirming.PowerCycle(it.label) }
                        Asked.Disconnect -> device.disconnectConfirm?.let { Confirming.Disconnect(it) }
                        null -> null
                    },
            )
        }
    }
}

private fun Problem.shown(
    retryInS: UInt?,
    locked: Boolean,
    buttons: List<RemedyButton> = remedyButtons(remedy),
) = ProblemShown(line, detail, buttons, retryInS, locked)

/** A tile per slot, each node at its place on the board; with no slots, a tile per node. */
private fun tiles(device: DeviceModel): List<NodeCard?> {
    if (device.slots.toInt() == 0) return device.nodes
    val byTile = device.nodes.associateBy { it.tile.toInt() }
    return List(device.slots.toInt()) { byTile[it] }
}
