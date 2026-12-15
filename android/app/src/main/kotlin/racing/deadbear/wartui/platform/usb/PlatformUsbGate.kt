package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import racing.deadbear.wartui.platform.permissions.SystemPrompts
import kotlin.time.Duration.Companion.seconds

/**
 * The [UsbGate]'s rules over a [UsbHost] and a [PortsSink]. One per process, in the process's
 * [scope].
 *
 * **The state is derived**, from what is plugged in and a [Record] of what became of it, by
 * [UsbBridge.id]. That id names one plug, so what was noted of the last plug lapses by itself.
 *
 * **Attaching runs in [scope], never in a caller's.** The binding needs every `attach` to finish,
 * and a ViewModel may go away during one.
 *
 * **Two locks, and neither is held for the other's work.** Android's dialog takes [prompts]'
 * turn. [cable] covers the hand-over to Rust and its undoing, so `attach` and `detach` never
 * overlap and follow the cable's order. An unplug never waits for the dialog, which can be lost
 * behind the app: unplugging is how the operator recovers it, and ends the wait.
 *
 * **A replug connects by itself while [linkIsUsb]**, so the link that lost the cable finds the port
 * again. Only a device that newly appears does: one already on a hub was not the operator's pick,
 * and what is plugged in at launch is no replug. One that appears beside another waits until it is
 * the only one. A replug refused is watched until it is unplugged: Android's own offer may still be
 * up behind the app's dialog, and accepting it grants the device with no answer. Connecting where
 * no link is over USB is [UsbAutoConnect]'s.
 *
 * **A refusal lasts until the device reads granted.** Whoever tried, a grant from anywhere since
 * makes the plug one to attach again.
 */
class PlatformUsbGate(
    private val host: UsbHost,
    private val ports: PortsSink,
    private val prompts: SystemPrompts,
    private val linkIsUsb: () -> Boolean,
    private val scope: CoroutineScope,
) : UsbGate {
    private val record = MutableStateFlow(Record())

    override val state: StateFlow<UsbState> =
        combine(host.attached, record, ::usbState)
            .stateIn(scope, SharingStarted.Eagerly, usbState(host.attached.value, record.value))

    /** Held while [attempt] is read and replaced, never while one runs. */
    private val starting = Mutex()
    private var attempt: Attempt? = null

    /** Held while a device is opened and attached, or detached and released. */
    private val cable = Mutex()

    /**
     * Guards [chosen]. A JVM lock rather than a [Mutex], so [otherLinkChosen] writes it from the
     * main thread without suspending, before the intent it precedes is sent.
     */
    private val choosing = Any()

    /** How many times the operator chose a link other than USB. */
    private var chosen = 0

    init {
        scope.launch { watch() }
    }

    override suspend fun connect(): Boolean {
        val tried =
            starting.withLock {
                val id = target()?.id ?: return false
                val running = attempt?.takeIf { it.id == id && it.answer.isActive }
                // One that began by itself is the operator's from here on.
                if (running != null) Attempt(id, byOperator = true, running.answer).also { attempt = it } else start(id, byOperator = true)
            }
        return tried.answer.await()
    }

    override suspend fun connectUntried(
        id: Int,
        then: () -> Unit,
    ) {
        val since = synchronized(choosing) { chosen }
        val tried =
            starting.withLock {
                if (target()?.id != id || plugged(id)?.granted != true) return
                // A replug's own attempt does not say that a link follows. The link it was for may
                // have ended since [linkIsUsb] was read.
                standing(id) ?: start(id, byOperator = false)
            }
        if (!tried.answer.await()) return
        // Read again after the wait, which the operator's CONNECT may have joined.
        if (starting.withLock { attempt?.let { it.id == id && !it.byOperator } != true }) return
        // Held across [then], so an operator's choice comes wholly before it or wholly after.
        synchronized(choosing) { if (chosen == since) then() }
    }

    override fun otherLinkChosen() {
        synchronized(choosing) { chosen++ }
    }

    /**
     * The attempt at device [id] that still stands. One that ended in a refusal stands no longer
     * once the device reads granted. Called under [starting].
     */
    private fun standing(id: Int): Attempt? =
        attempt?.takeIf { it.id == id && (it.answer.isActive || record.value.refused != id || plugged(id)?.granted != true) }

    /** Begin an attempt at device [id]. Called under [starting]. */
    private fun start(
        id: Int,
        byOperator: Boolean,
    ) = Attempt(id, byOperator, scope.async { run(id) }).also { attempt = it }

    /** The device a connect is for: the attached one, else the only one. */
    private fun target(): UsbBridge? {
        val attached = host.attached.value
        return record.value.held?.let { attached.byId(it.id) } ?: attached.singleOrNull()
    }

    private suspend fun run(id: Int): Boolean {
        record.update { it.forget(id) }
        return permitted(id) && cable.withLock { handOver(id) }
    }

    /**
     * Whether the operator lets the app use device [id], asking when they have not said. The
     * dialog's answer is not the only end of the wait. A grant made by accepting Android's offer
     * to open the app sends no answer, and an unplugged device's dialog may give none.
     */
    private suspend fun permitted(id: Int): Boolean {
        if (plugged(id)?.granted == true) return true
        val allowed =
            coroutineScope {
                val settled = async { settled(id) }
                val asked = async { prompts.alone { ask(id) } }
                select {
                    settled.onAwait { false }
                    asked.onAwait { it }
                }.also {
                    settled.cancel()
                    asked.cancel()
                }
            }
        // What the device reads now wins over the answer, which may be older.
        val bridge = plugged(id) ?: return false
        if (bridge.granted || allowed) return true
        record.update { it.copy(refused = id) }
        return false
    }

    /** Wait until device [id] reads granted, or is unplugged. */
    private suspend fun settled(id: Int) {
        host.attached.first { attached -> attached.byId(id)?.granted != false }
    }

    /** Show Android's dialog. The turn to show it may come after a grant or an unplug. */
    private suspend fun ask(id: Int): Boolean {
        val bridge = plugged(id) ?: return false
        if (bridge.granted) return true
        record.update { it.copy(asking = id) }
        try {
            return host.requestPermission(bridge)
        } finally {
            record.update { it.copy(asking = null) }
        }
    }

    /**
     * Open device [id] and hand it to Rust. Called under [cable]. The device may be unplugged
     * before, during or after, so what is gone is let go of at both ends.
     */
    private suspend fun handOver(id: Int): Boolean {
        letGoOfGone()
        if (record.value.held?.id == id) return true
        val bridge = plugged(id) ?: return false
        val fd = host.open(bridge) ?: return failed(id, UsbFailure.CouldNotOpen, null)
        return when (val result = ports.attach(fd)) {
            AttachResult.Attached -> {
                record.update { it.copy(held = bridge) }
                letGoOfGone()
                record.value.held != null
            }

            is AttachResult.Refused -> {
                if (result.stillYours) host.close(fd)
                host.release(bridge)
                val why = if (result.stillYours) UsbFailure.NotABridgePort else UsbFailure.DeviceRefused
                failed(id, why, result.detail)
            }
        }
    }

    private fun failed(
        id: Int,
        why: UsbFailure,
        detail: String?,
    ): Boolean {
        record.update { it.copy(failed = Failure(id, UsbState.Failed(why, detail))) }
        return false
    }

    /** Detach and release the held device once it is unplugged. Called under [cable]. */
    private fun letGoOfGone() {
        val held = record.value.held ?: return
        if (plugged(held.id) != null) return
        ports.detach()
        host.release(held)
        record.update { it.copy(held = null) }
    }

    /**
     * Follow the cable. An unplug and a replug can arrive as one change, so each is told by the
     * ids rather than by a port that reads empty between them. The first reading is what was
     * plugged in at launch, which is no replug.
     */
    private suspend fun watch() {
        var known: Set<Int>? = null
        host.attached.collect { attached ->
            cable.withLock { letGoOfGone() }
            val ids = attached.map { it.id }.toSet()
            val new = known?.let { ids - it }.orEmpty()
            known = ids
            // On its own, so the next unplug is heard while Android's dialog is up.
            if (linkIsUsb()) new.forEach { scope.launch { reconnect(it) } }
        }
    }

    /**
     * Attach the replugged device [id]. Android may raise its own offer at the plug, which grants
     * the device when accepted, so a grant gets [GRANT_WAIT] to arrive before this one asks.
     */
    private suspend fun reconnect(id: Int) {
        withTimeoutOrNull(GRANT_WAIT) { settled(id) }
        if (!leftAlone(id)) return
        // The operator may have tapped CONNECT meanwhile, and been asked, or have disconnected.
        val tried =
            starting.withLock {
                attempt?.takeIf { it.id == id } ?: if (linkIsUsb() && target()?.id == id) start(id, byOperator = false) else null
            } ?: return
        if (tried.answer.await() || record.value.refused != id) return
        grantedLater(id)
    }

    /**
     * Attach the refused device [id] once it reads granted, without asking again, while the link
     * is over USB. Whether it is, is read as the grant comes: the link cannot turn to USB without
     * this device, which is not granted until then.
     */
    private suspend fun grantedLater(id: Int) {
        host.attached.first { attached -> attached.byId(id)?.granted != false }
        if (!leftAlone(id)) return
        val tried =
            starting.withLock {
                // A grant during an attempt is that attempt's.
                if (!linkIsUsb() || target()?.id != id || plugged(id)?.granted != true) return
                standing(id) ?: start(id, byOperator = false)
            }
        tried.answer.await()
    }

    /**
     * Wait until device [id] is the only one plugged in, for as long as the operator leaves two.
     * False once it is unplugged, or once another is held: the link has its device then, and [id]
     * was not the one it lost.
     */
    private suspend fun leftAlone(id: Int): Boolean =
        combine(host.attached, record) { attached, record ->
            when {
                attached.byId(id) == null -> false
                record.held != null && record.held.id != id -> false
                attached.size == 1 -> true
                else -> null
            }
        }.filterNotNull().first()

    private fun plugged(id: Int): UsbBridge? = host.attached.value.byId(id)

    private companion object {
        val GRANT_WAIT = 1.seconds
    }
}

/**
 * A connect to device [id], which every call for that device shares. [byOperator] is whether the
 * operator's CONNECT began or joined it.
 */
private class Attempt(
    val id: Int,
    val byOperator: Boolean,
    val answer: Deferred<Boolean>,
)

/** What the gate knows of the devices beyond what Android says, each by [UsbBridge.id]. */
private data class Record(
    /** The device Rust has, whose connection the host keeps open. */
    val held: UsbBridge? = null,
    /** The device Android's dialog is up for. */
    val asking: Int? = null,
    val refused: Int? = null,
    val failed: Failure? = null,
) {
    /** A new try at device [id] clears how the last one ended. */
    fun forget(id: Int) = copy(refused = refused.takeIf { it != id }, failed = failed.takeIf { it?.id != id })
}

private data class Failure(
    val id: Int,
    val state: UsbState.Failed,
)

private fun List<UsbBridge>.byId(id: Int): UsbBridge? = firstOrNull { it.id == id }

private fun usbState(
    attached: List<UsbBridge>,
    record: Record,
): UsbState {
    if (attached.any { it.id == record.held?.id }) return UsbState.Attached
    if (attached.size > 1) return UsbState.Several
    val bridge = attached.firstOrNull() ?: return UsbState.Absent
    if (record.failed?.id == bridge.id) return record.failed.state
    return UsbState.Plugged(
        granted = bridge.granted,
        refused = record.refused == bridge.id && !bridge.granted,
        asking = record.asking == bridge.id,
    )
}
