package racing.deadbear.wartui.ui.device

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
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
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.NodeCard
import racing.deadbear.wartui.core.Problem
import racing.deadbear.wartui.core.Remedy
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.UpdateOffer
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.usb.UsbGate
import racing.deadbear.wartui.platform.usb.UsbState

/**
 * The Device tab's state, from the app core's model, and its taps, as intents.
 *
 * What is shown, locked or worded is the model's, but for the USB row, which is the USB gate's.
 * The ViewModel's own state is which tile is picked, whether the receiver's sky is open, whether
 * the device settings sheet is open, and which confirmation is up, the update's, its stop's and
 * FORGET ALL PAIRINGS' among them: the core has no part in them until the operator acts. Each
 * confirmation closes when the model takes away what it would send, and its YES reads the model
 * again before sending. The settings sheet opens with the link down too, its actions locked by the
 * model, and closes when the stage changes or the card goes. FORGET ALL PAIRINGS closes the sheet
 * as its confirmation opens, since one sheet is up at a time.
 *
 * Only an operator's action asks for a permission. FIND DEVICES, a tap on a device and a retry
 * ask for Bluetooth through [bluetooth] while it was never asked, after a message saying why, then
 * send their intent whatever the answer. NO THANKS, a swipe or a refusal still sends it, and the
 * radio's refusal comes back as the model's problem, which offers ALLOW BLUETOOTH. Nothing here
 * asks for location, which waits for Start or the Map tab (`LocationPrompter`), and SIMULATE asks
 * nothing. UPDATE's YES asks for notifications through [notifications] once it sends the update,
 * as Start does, so the update's notification shows in the shade. Each prompter says why before
 * Android's dialog, and the update runs whatever the operator answers to either.
 * Nothing is sent at construction either: the core connects a remembered device itself, and
 * `UsbAutoConnect` a device on USB that is granted already, for the process rather than this tab.
 *
 * Bluetooth turning granted while the problem asks for it retries, whether ALLOW BLUETOOTH's
 * prompt granted it or the operator did in Android's settings, which the app learns only on
 * return. That watch asks for nothing, so it keeps the rule above. It is ALLOW BLUETOOTH's only
 * retry, so a grant sends one intent.
 *
 * CONNECT on the USB row, and TRY AGAIN on a USB problem, go through [usb], which asks for the
 * device where it is not granted, and send `ConnectUsb` once it is attached. The core swaps a link
 * being opened for it in one step, so nothing is disconnected first. With a link over USB already,
 * down for want of its device, attaching is all: the link finds the port by itself.
 *
 * The operator's last choice of link is the only one that waits ([choose]). A choice can wait long:
 * for a prompt's answer, or behind a USB dialog lost out of sight, which holds every other prompt
 * back. One left waiting would otherwise send its intent later, over what the operator chose since.
 * Any choice but USB also tells [usb] first, so a USB device it is attaching by itself does not
 * then take the link over the operator's choice.
 *
 * [debug] shows SIMULATE: a simulated capture is test data, so a release build offers none.
 */
class DeviceViewModel(
    private val core: AppCore,
    private val gate: PermissionGate,
    private val bluetooth: BluetoothPrompter,
    private val notifications: NotificationPrompter,
    private val usb: UsbGate,
    private val screens: SystemScreens,
    private val debug: Boolean = BuildConfig.DEBUG,
) : ViewModel() {
    private val local = MutableStateFlow(Local())

    /** The choice of link that waits, or the last one that did. Read and written on the main thread alone. */
    private var choice: Choice? = null

    val uiState: StateFlow<DeviceUiState> =
        combine(core.models, usb.state, local) { model, usb, local -> deviceUiState(model, usb, local, debug) }
            .stateIn(
                viewModelScope,
                SharingStarted.Eagerly,
                deviceUiState(core.models.value, usb.state.value, local.value, debug),
            )

    init {
        // A pick or a confirmation outlives no node and no line it names, and a power-cycle
        // confirmation closes when the model locks its node.
        viewModelScope.launch {
            core.models.collect { model -> local.update { it.forgetGone(model.device, model.stage) } }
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
                    // Any other choice that waits sends an intent of its own, if any is due.
                    val superseded = waiting(Choosing.Bluetooth) || waiting(Choosing.Usb)
                    if (problem?.remedy == Remedy.GRANT_BLUETOOTH && !superseded) retry(problem.bridge)
                }
        }
    }

    fun find() {
        choose(Choosing.Bluetooth) {
            bluetooth.onAction()
            send(DeviceIntent.FindBridges)
        }
    }

    /** Connect to the nearby device keyed [key]. */
    fun pick(key: String) {
        choose(Choosing.Bluetooth) {
            bluetooth.onAction()
            send(DeviceIntent.Connect(key))
        }
    }

    /** Connect to the device on USB. A tap during one connect is ignored: its dialog may be up. */
    fun connectUsb() {
        if (waiting(Choosing.Usb)) return
        choose(Choosing.Usb) { if (usb.connect() && !linkFindsPort()) send(DeviceIntent.ConnectUsb) }
    }

    /**
     * Whether a device is linked over USB, so its link opens the port again once the device is
     * attached. The core refuses a `ConnectUsb` then, with a notice that would only puzzle.
     */
    private fun linkFindsPort(): Boolean {
        val model = core.models.value
        val linked = model.stage != Stage.NO_BRIDGE && model.stage != Stage.CONNECTING
        return linked && model.link.kind == LinkOver.USB
    }

    /**
     * What [button] of the problem's remedy does. A retry goes to the device the problem names, and
     * a USB problem's goes over USB again.
     */
    fun remedy(button: RemedyButton) {
        val problem = core.models.value.device.connect.problem
        val bridge = problem?.bridge
        when (button) {
            RemedyButton.TurnOn -> {
                choose(Choosing.Bluetooth) { if (screens.enableBluetooth()) retry(bridge) }
            }

            RemedyButton.Allow -> {
                when (gate.state.value.bluetooth) {
                    // Granted already, no change comes for the watch in init to retry on.
                    Grant.Granted -> {
                        choose(Choosing.Bluetooth) { retry(bridge) }
                    }

                    // A grant turns the gate's state, and the watch in init retries.
                    Grant.NotAsked, Grant.Denied -> {
                        choose(Choosing.Grant) { gate.request(AppPermission.Bluetooth) }
                    }

                    // Refused for good, the system shows no dialog: only the app's settings grant it.
                    Grant.DeniedForGood -> {
                        choice?.wait?.cancel()
                        screens.appSettings()
                    }
                }
            }

            RemedyButton.TryAgain -> {
                if (problem?.over == LinkOver.USB) retryUsb() else choose(Choosing.Bluetooth) { retry(bridge) }
            }

            RemedyButton.BluetoothSettings -> {
                screens.bluetoothSettings()
            }

            RemedyButton.Update -> {
                update()
            }
        }
    }

    /** Leave the ready wait. */
    fun cancel() = sendNow(DeviceIntent.Disconnect)

    /** Ask first while the model says what a disconnect would end. */
    fun disconnect() {
        if (core.models.value.device.disconnectConfirm != null) {
            local.update { it.copy(asked = Asked.Disconnect) }
        } else {
            sendNow(DeviceIntent.Disconnect)
        }
    }

    fun confirmDisconnect() {
        if (local.value.asked != Asked.Disconnect) return
        local.update { it.copy(asked = null) }
        sendNow(DeviceIntent.Disconnect)
    }

    fun openPairing() = send(DeviceIntent.OpenPairing)

    /** Open the device settings sheet, while a device is linked and the model gives its card. */
    fun openSettings() {
        val model = core.models.value
        if (model.stage.linked() && model.device.bridge != null) local.update { it.copy(settingsAt = model.stage) }
    }

    fun closeSettings() {
        local.update { it.copy(settingsAt = null) }
    }

    /**
     * Ask first: FORGET ALL PAIRINGS takes a tap only while the model gives the card with no lock.
     * The confirmation takes the settings sheet's place.
     */
    fun forgetPairings() {
        val model = core.models.value
        if (model.device.forgettable()) local.update { it.copy(asked = Asked.ForgetPairings(model.stage), settingsAt = null) }
    }

    fun confirmForgetPairings() {
        val asked = local.value.asked as? Asked.ForgetPairings ?: return
        local.update { it.copy(asked = null) }
        // The card may have gone or locked since the ask, or the stage moved on, before the
        // model's update reached it.
        val model = core.models.value
        if (model.stage == asked.at && model.device.forgettable()) send(DeviceIntent.ForgetPairings)
    }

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

    /** Ask first: UPDATE runs only while the model offers it unlocked. */
    fun update() {
        if (offered() != null) local.update { it.copy(asked = Asked.Update(core.models.value.stage)) }
    }

    fun confirmUpdate() {
        val asked = local.value.asked as? Asked.Update ?: return
        local.update { it.copy(asked = null) }
        // The offer may have gone or locked since the ask, or the stage moved on, before the
        // model's update reached it.
        if (core.models.value.stage != asked.at || offered() == null) return
        send(DeviceIntent.Update)
        viewModelScope.launch { notifications.onAction() }
    }

    /** Ask first: STOP takes a tap only while the model gives it no lock. */
    fun stopUpdate() {
        if (stoppable()) local.update { it.copy(asked = Asked.StopUpdate) }
    }

    fun confirmStopUpdate() {
        if (local.value.asked != Asked.StopUpdate) return
        local.update { it.copy(asked = null) }
        if (stoppable()) send(DeviceIntent.StopUpdate)
    }

    /** Put the last update's outcome away. */
    fun dismissUpdate() = send(DeviceIntent.DismissUpdate)

    private fun offered(): UpdateOffer? =
        core.models.value.device.update.offer
            ?.takeIf { it.lock == null }

    private fun stoppable(): Boolean =
        core.models.value.device.update.running
            ?.let { it.stopLock == null } ?: false

    /** Answer no to the confirmation that is up. */
    fun cancelConfirm() {
        local.update { it.copy(asked = null) }
    }

    /** Open the simulator with a full device's nodes. */
    fun simulate() = sendNow(DeviceIntent.Simulate(SIMULATED_NODES))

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

    /** With nothing on the port the gate has nothing to ask for, and the core's own notice answers the tap. */
    private fun retryUsb() {
        if (usb.state.value == UsbState.Absent && !waiting(Choosing.Usb)) sendNow(DeviceIntent.ConnectUsb) else connectUsb()
    }

    /**
     * Run [act], the operator's latest choice of link, in place of any that still waits. Only the
     * wait is cancelled: a USB attach under way is the gate's, and runs to its end there. [act]
     * waits for the replaced wait to finish, since its cleanup, such as a prompter's lock, must be
     * released before the new choice asks.
     */
    private fun choose(
        choosing: Choosing,
        act: suspend () -> Unit,
    ) {
        val previous = choice?.wait
        previous?.cancel()
        if (choosing != Choosing.Usb) usb.otherLinkChosen()
        // Started once noted: on the main thread it runs at once, and the grant watch reads the note.
        val wait =
            viewModelScope.launch(start = CoroutineStart.LAZY) {
                previous?.join()
                act()
            }
        choice = Choice(choosing, wait)
        wait.start()
    }

    /** Send [intent], a choice of link that waits for nothing, in place of any that still waits. */
    private fun sendNow(intent: DeviceIntent) {
        choice?.wait?.cancel()
        if (intent != DeviceIntent.ConnectUsb) usb.otherLinkChosen()
        send(intent)
    }

    private fun waiting(choosing: Choosing): Boolean = choice?.let { it.choosing == choosing && it.wait.isActive } ?: false

    private suspend fun retry(bridge: String?) {
        bluetooth.onAction()
        send(bridge?.let { DeviceIntent.Connect(it) } ?: DeviceIntent.FindBridges)
    }

    private fun send(intent: DeviceIntent) = core.send(WartuiIntent.Device(intent))

    private companion object {
        const val SIMULATED_NODES: UByte = 14u
    }
}

/**
 * The buttons a problem with [remedy] offers on the Finding screen, which names [bridge] or no
 * device. With none named, TRY AGAIN is a survey, which FIND DEVICES beside it already is. One
 * [over] USB names none either, and keeps its TRY AGAIN, which opens USB. UPDATE shows only while
 * the model [offered] an update: with none, it would do nothing.
 */
internal fun findingButtons(
    remedy: Remedy,
    bridge: String?,
    over: LinkOver?,
    offered: Boolean,
): List<RemedyButton> {
    val survey = bridge == null && over != LinkOver.USB
    return remedyButtons(remedy).filterNot { (it == RemedyButton.TryAgain && survey) || (it == RemedyButton.Update && !offered) }
}

/**
 * The buttons a problem with [remedy] offers on the Connecting screen. UPDATE waits for the
 * problem to settle at no device, where its confirmation opens.
 */
internal fun connectingButtons(remedy: Remedy): List<RemedyButton> = remedyButtons(remedy).filterNot { it == RemedyButton.Update }

/** The buttons [remedy] offers. A new remedy fails to compile here until the tab draws it. */
fun remedyButtons(remedy: Remedy): List<RemedyButton> =
    when (remedy) {
        Remedy.TURN_BLUETOOTH_ON -> listOf(RemedyButton.TurnOn)
        Remedy.GRANT_BLUETOOTH -> listOf(RemedyButton.Allow)
        Remedy.RETRY -> listOf(RemedyButton.TryAgain)
        Remedy.ACCEPT_PAIRING -> emptyList()
        Remedy.POWER_CYCLE_BRIDGE -> listOf(RemedyButton.TryAgain, RemedyButton.BluetoothSettings)
        Remedy.FORGET_IN_SYSTEM_SETTINGS -> listOf(RemedyButton.BluetoothSettings)
        Remedy.UPDATE_BRIDGE -> listOf(RemedyButton.Update)
        Remedy.UPDATE_APP, Remedy.WAIT -> emptyList()
    }

/** What a choice of link waits for, and so who sends its intent. */
private enum class Choosing {
    /** A Bluetooth prompt, if any, and then the choice's own intent. */
    Bluetooth,

    /** ALLOW BLUETOOTH's answer alone: the watch on the grant retries. */
    Grant,

    /** The device on USB, attached. */
    Usb,
}

private class Choice(
    val choosing: Choosing,
    val wait: Job,
)

/** The ViewModel's own state. */
private data class Local(
    val picked: UByte? = null,
    val skyOpen: Boolean = false,
    val asked: Asked? = null,
    /** The stage the device settings sheet opened at, while it is open. */
    val settingsAt: Stage? = null,
)

/** The confirmation asked for, by what it acts on. */
private sealed interface Asked {
    data class PowerCycle(
        val slot: UByte,
    ) : Asked

    data object Disconnect : Asked

    /**
     * Update, asked at stage [at]. The model is a StateFlow, so a connect can pass from no device
     * to a device held without the collector seeing the stage between, where the offer locks: the
     * ask would otherwise reopen over the device's own offer.
     */
    data class Update(
        val at: Stage,
    ) : Asked

    data object StopUpdate : Asked

    /** FORGET ALL PAIRINGS, asked at stage [at], keyed on it as [Update] is. */
    data class ForgetPairings(
        val at: Stage,
    ) : Asked
}

/** Whether the model offers FORGET ALL PAIRINGS: its card is given, with no lock. */
private fun DeviceModel.forgettable(): Boolean = bridge.let { it != null && it.forgetLock == null }

private fun Local.forgetGone(
    device: DeviceModel,
    stage: Stage,
): Local {
    val present = { slot: UByte -> device.nodes.any { it.slot == slot } }
    val unlocked = { slot: UByte -> device.nodes.any { it.slot == slot && it.powerCycleLock == null } }
    val asked =
        when (asked) {
            is Asked.PowerCycle -> asked.takeIf { unlocked(it.slot) }
            Asked.Disconnect -> asked.takeIf { device.disconnectConfirm != null }
            is Asked.Update -> asked.takeIf { it.at == stage && device.update.offer.let { offer -> offer != null && offer.lock == null } }
            Asked.StopUpdate -> asked.takeIf { device.update.running.let { it != null && it.stopLock == null } }
            is Asked.ForgetPairings -> asked.takeIf { it.at == stage && device.forgettable() }
            null -> null
        }
    // Keyed on its stage, as an update's confirmation is: a stage passed unseen still closes it.
    val settingsAt = settingsAt?.takeIf { it == stage && device.bridge != null }
    return copy(picked = picked?.takeIf(present), asked = asked, settingsAt = settingsAt)
}

/** Whether a device is linked at this stage, so the Device tab draws its card. */
private fun Stage.linked(): Boolean =
    when (this) {
        Stage.NO_BRIDGE, Stage.CONNECTING -> false
        Stage.IDLE, Stage.WAITING_FOR_FIX, Stage.SCANNING, Stage.STOPPING, Stage.SUMMARY, Stage.UPDATING -> true
    }

private fun deviceUiState(
    model: AppModel,
    usb: UsbState,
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
                        val offer = device.update.offer
                        val buttons = findingButtons(problem.remedy, problem.bridge, problem.over, offered = offer != null)
                        problem.shown(connect.retryInS, locked, usb, buttons, offer)
                    },
                usb = usbRow(usb),
                showSimulate = debug,
                outcome = device.update.outcome,
                confirming = confirming(local.asked, device),
            )
        }

        Stage.CONNECTING -> {
            val problem =
                connect.problem?.let { problem ->
                    problem.shown(connect.retryInS, locked = connect.retryInS != null, usb, connectingButtons(problem.remedy))
                }
            // Already what is being opened: CONNECT would open it again from the start.
            val opening = model.link.kind == LinkOver.USB && usb == UsbState.Attached
            DeviceUiState.Connecting(connect.progress, problem, usbRow(usb).takeUnless { opening }, device.update.outcome)
        }

        Stage.IDLE, Stage.WAITING_FOR_FIX, Stage.SCANNING, Stage.STOPPING, Stage.SUMMARY, Stage.UPDATING -> {
            DeviceUiState.Connected(
                card = device.bridge,
                update = device.update,
                nodesLine = device.nodesLine,
                tiles = tiles(device),
                picked = device.nodes.firstOrNull { it.slot == local.picked },
                receiver = device.receiver,
                skyOpen = local.skyOpen,
                faults = device.faults,
                notes = device.notes,
                usb = usbRow(usb).takeIf { model.link.kind == LinkOver.USB && usb != UsbState.Attached },
                confirming = confirming(local.asked, device),
                settings =
                    device.bridge
                        ?.takeIf { local.settingsAt == model.stage }
                        ?.let { DeviceSettingsShown(it.bonds, it.bondsMax, it.pairing, it.pairingLock, it.pairingOffered, it.forgetLock) },
            )
        }
    }
}

/** The confirmation [asked] for, worded from [device], or none once what it acts on is gone. */
private fun confirming(
    asked: Asked?,
    device: DeviceModel,
): Confirming? =
    when (asked) {
        is Asked.PowerCycle -> device.nodes.firstOrNull { it.slot == asked.slot }?.let { Confirming.PowerCycle(it.label) }
        Asked.Disconnect -> device.disconnectConfirm?.let { Confirming.Disconnect(it) }
        is Asked.Update -> device.update.offer?.let { Confirming.Update(it.lines, it.warning) }
        Asked.StopUpdate -> Confirming.StopUpdate
        is Asked.ForgetPairings -> device.bridge?.let { Confirming.ForgetPairings(it.forgetConfirm) }
        null -> null
    }

/**
 * The problem with its [buttons]. [retryInS] and [locked] hold a scan start, so they say nothing of
 * a USB problem, whose retry waits only while Android's dialog is up.
 */
private fun Problem.shown(
    retryInS: UInt?,
    locked: Boolean,
    usb: UsbState,
    buttons: List<RemedyButton>,
    update: UpdateOffer? = null,
) = if (over == LinkOver.USB) {
    ProblemShown(line, detail, buttons, retryInS = null, locked = usb.asking(), update = update)
} else {
    ProblemShown(line, detail, buttons, retryInS, locked, update)
}

private fun UsbState.asking(): Boolean = this is UsbState.Plugged && asking

/** An attached device draws as a plugged one, where its row is drawn at all: no link is open over it. */
private fun usbRow(state: UsbState): UsbRow? =
    when (state) {
        UsbState.Absent -> null
        UsbState.Several -> UsbRow.Several
        is UsbState.Plugged -> UsbRow.Plugged(refused = state.refused, locked = state.asking)
        UsbState.Attached -> UsbRow.Plugged(refused = false, locked = false)
        is UsbState.Failed -> UsbRow.Failed(state.why, state.detail)
    }

/** A tile per slot, each node at its place on the board; with no slots, a tile per node. */
private fun tiles(device: DeviceModel): List<NodeCard?> {
    if (device.slots.toInt() == 0) return device.nodes
    val byTile = device.nodes.associateBy { it.tile.toInt() }
    return List(device.slots.toInt()) { byTile[it] }
}
