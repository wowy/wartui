package racing.deadbear.wartui.gatt

import racing.deadbear.wartui.core.Completion
import racing.deadbear.wartui.core.Heard
import racing.deadbear.wartui.core.LinkUuids
import racing.deadbear.wartui.core.RadioDriver
import racing.deadbear.wartui.core.RadioError
import racing.deadbear.wartui.core.RadioErrorKind
import racing.deadbear.wartui.core.RadioInterface
import java.util.concurrent.ConcurrentHashMap

/**
 * Android's Bluetooth as the link's radio: the binding's [RadioDriver], which the app starts the
 * core with.
 *
 * It keeps to `crates/wartui-ffi/README.md` § "What a phone's adapter keeps to":
 *
 * - **A request returns at once and is answered once.** Every method hands its work to [serial]
 *   and returns. Each request's answer goes to the sink exactly once, whatever becomes of its
 *   link: a link that drops, is closed or is replaced fails the requests waiting on it.
 * - **It reports for the current link only.** A peer has at most one link here. One closed or
 *   replaced leaves the table at once, and what Android still says of it reaches nothing but its
 *   own shutdown. A drop is reported, and then the link is gone, before a later `connect` to the
 *   same peer is looked at, since [serial] runs one task at a time, in order.
 * - **Calls arrive on any thread**, and so do Android's callbacks. All of them run on [serial],
 *   one at a time and in order. `mtu` and `isConnected` answer at once from what [serial]'s
 *   tasks last noted.
 * - **A larger MTU is asked for before `connect` is answered**, so the first `mtu` the library
 *   reads is the one the link will keep.
 * - **A connect that may not pair, to a peer Android holds no bond for, fails as `NO_BOND`**
 *   before connecting. Android would pair on the connect, and the library decides whether that
 *   may happen. The adapter only reports the bond.
 * - **A pairing that failed is `PAIRING_FAILED`**: on a link to a peer Android held no bond for at
 *   connect, with no bond made since, either the link saw Android's bond state rise to bonding and
 *   fall back to none and then ended or a request failed, or the link ended while its
 *   subscription waited for an answer. A fall the link did not see begin may be an earlier try's
 *   pairing. The adapter reports what it saw; the library words it.
 * - **A pairing request the operator declined is `PAIRING_NOT_ACCEPTED`**: the bond state fell
 *   back to none while the subscription waited, and the link stayed up. The library then closes
 *   the link and does not ask again.
 *
 * Android runs one GATT operation at a time on a link, and refuses a second. So each link keeps
 * a queue, and starts an operation when the one before it has answered.
 *
 * Android says that a bonded peer refused the bond apart from the link's end, in a broadcast
 * that can arrive after it. So the end of a bonded peer's link waits [BOND_WORD_WITHIN_MS] for
 * that word before it is reported, and is reported at once when the word comes or the library
 * closes or replaces the link. Requests made in the wait fail with the end's error, and so does
 * one that arrives after it: the library's next request races the drop to [serial], and a
 * bare "no link" would hide why.
 *
 * Android pairs with a peer it held no bond for at connect as the phone subscribes, and may never
 * say that it began: against a device outside its pairing window, a phone on Android 13 sees the
 * device end the link before Android's bond state leaves none, and the end's status is 0. So the
 * end of such a link while its subscription waits for an answer is a failed pairing, with or
 * without Android's word, and is reported at once. An end Android names as a timeout is not:
 * range ends a pairing so, and the timeout is the better account. Nor is an end once the phone
 * holds a bond, since Android may pair again on the same link.
 *
 * When the operator declines the pairing request, Android leaves the link up and never answers the
 * subscription. Android says that the bond fell and that the link ended apart, and promises no
 * order. So the subscription waits [DECLINE_END_WITHIN_MS] after the fall for an end, and fails as
 * declined only when none comes. Taking a link that ended for a decline would stop the library's
 * retries. No bench has seen a fall come first: a device outside its pairing window ends the link
 * before the bond state leaves none (`docs/android-terminal-findings.md`).
 *
 * A connect whose MTU request Android fails waits [MTU_END_WITHIN_MS] the same way. Android
 * fails that request as its own security takes a link down, a few milliseconds before it says
 * the link ended. Answered at once, the connect would succeed on a dead link, and the library's
 * next request would fail in whichever of three ways the race fell.
 *
 * It decides nothing else: no retry and no other timeout. The link driver in `wartui-bridge`
 * times each call, and closes or abandons what it gives up on.
 *
 * Give the sink with [attach] before the first call. In the app the sink is the binding's `Radio`
 * made over this driver, which [RadioInterface] lets a test stand in for.
 *
 * One departure from `.claude/agents/android-developer.md` is deliberate: its tests run against
 * the hand-written fakes in `Fakes.kt`, not Mockito. They are the scripted phone the adapter
 * contract above is tested against, and a mock cannot play a GATT conversation in order.
 */
class GattDriver(
    private val stack: Stack,
    private val serial: Serial,
    private val uuids: LinkUuids,
) : RadioDriver {
    @Volatile
    private var sink: RadioInterface? = null

    /** Each peer's current link. Read and written on [serial] alone. */
    private val links = HashMap<String, Held>()

    /** Why each peer's last link ended, when it dropped, until the next connect to the peer. */
    private val ends = HashMap<String, RadioError>()

    /** The MTU of each link that is up, for the two calls that answer at once. */
    private val up = ConcurrentHashMap<String, Int>()

    private var scanning = false

    /**
     * The scan request not answered yet. Android says that a scan did not start only after its
     * call returns, so the answer waits [SCAN_START_WITHIN_MS] for that word, or for the first
     * advertisement, which says the scan runs.
     */
    private var starting: ULong? = null

    fun attach(sink: RadioInterface) {
        this.sink = sink
    }

    /** Stop the scan and close every link: what the app does when nothing is left to report to. */
    fun shutdown() =
        serial.run {
            stopScanning()
            links.keys.toList().forEach { release(it, unsubscribe = false, why = "the radio shut down") }
        }

    override fun pairsOnConnect(): Boolean = true

    override fun recall(
        request: ULong,
        key: String,
    ) = serial.run {
        usable(request) { answer(request, Completion.Recalled(stack.knows(key))) }
    }

    override fun known(request: ULong) =
        serial.run {
            usable(request) {
                // A listing holds no advertisement, so no id: the library keeps those it knows.
                val bridges = stack.listed().map { Heard(it.peer, id = null, name = it.name, live = false) }
                answer(request, Completion.Known(bridges))
            }
        }

    override fun startScan(request: ULong) =
        serial.run {
            usable(request) {
                // Android refuses a second scan on the same callback.
                stopScanning()
                val failed =
                    stack.startScan(
                        heard = { advert -> serial.run { heard(advert) } },
                        failed = { code -> serial.run { scanFailed(code) } },
                    )
                if (failed == null) {
                    scanning = true
                    starting = request
                    serial.later(SCAN_START_WITHIN_MS) { if (starting == request) scanStarted() }
                } else {
                    answer(request, Completion.Failed(failed))
                }
            }
        }

    /** Answer the scan request that waits: the scan runs, or ran until it was stopped. */
    private fun scanStarted() {
        val request = starting ?: return
        starting = null
        answer(request, Completion.Done)
    }

    /** Android refused the scan after taking the call. A request still waiting fails with why. */
    private fun scanFailed(code: Int) {
        if (!scanning) return
        scanning = false
        stack.stopScan()
        val request = starting ?: return
        starting = null
        answer(request, Completion.Failed(Statuses.scan(code)))
    }

    override fun stopScan() = serial.run { stopScanning() }

    override fun connect(
        request: ULong,
        peer: String,
        mayPair: Boolean,
    ) = serial.run {
        usable(request) {
            val bonded = stack.bonded(peer)
            if (!mayPair && !bonded) {
                answer(request, failed(RadioErrorKind.NO_BOND, "this phone holds no bond for $peer"))
                return@usable
            }
            // A link left from an earlier try is not this one's: its callbacks would answer for it.
            release(peer, unsubscribe = false, why = "a new connection replaced it")
            ends.remove(peer)
            val held = Held(peer, made = !stack.linked(peer), unbonded = !bonded, connecting = request)
            val link = stack.connect(peer, uuids, held)
            if (link == null) {
                answer(request, failed(RadioErrorKind.OTHER, "Android has no device at $peer"))
            } else {
                held.link = link
                links[peer] = held
            }
        }
    }

    // The library gave up on the connect, so no `close` follows: this is the link's only end.
    override fun abandon(peer: String) =
        serial.run {
            release(peer, unsubscribe = false, why = "the connection was abandoned")
        }

    override fun discover(
        request: ULong,
        peer: String,
    ) = queue(request, peer, Op.Discover(request))

    override fun subscribe(
        request: ULong,
        peer: String,
    ) = queue(request, peer, Op.Subscribe(request))

    override fun write(
        request: ULong,
        peer: String,
        bytes: ByteArray,
        withResponse: Boolean,
    ) = queue(request, peer, Op.Write(request, bytes, withResponse))

    override fun mtu(peer: String): UShort = (up[peer] ?: MIN_MTU).toUShort()

    override fun isConnected(peer: String): Boolean = up.containsKey(peer)

    override fun close(
        peer: String,
        unsubscribe: Boolean,
    ) = serial.run {
        release(peer, unsubscribe, why = "the link was closed")
    }

    /** Run [work], or fail [request] when Android's Bluetooth cannot be used. */
    private fun usable(
        request: ULong,
        work: () -> Unit,
    ) {
        val why = stack.unusable()
        if (why == null) work() else answer(request, Completion.Failed(why))
    }

    private fun answer(
        request: ULong,
        outcome: Completion,
    ) {
        sink?.completed(request, outcome)
    }

    private fun failed(
        kind: RadioErrorKind,
        text: String,
    ) = Completion.Failed(RadioError(kind, text))

    private fun heard(advert: Advert) {
        if (!scanning) return
        scanStarted()
        // Only a bridge carries the id, and the library reads its octets from it.
        val id = advert.serviceData[uuids.id.toInt()] ?: return
        sink?.heard(Heard(advert.peer, id, advert.name, live = true))
    }

    private fun stopScanning() {
        if (!scanning) return
        scanStarted()
        scanning = false
        stack.stopScan()
    }

    private fun queue(
        request: ULong,
        peer: String,
        op: Op,
    ) = serial.run {
        val held = links[peer]
        if (held == null || !held.isUp) {
            val why = ends[peer] ?: RadioError(RadioErrorKind.DISCONNECTED, "no link to $peer is up")
            answer(request, Completion.Failed(why))
        } else {
            // On a link that dropped and has not said so, this waits to fail with its error.
            held.waiting.addLast(op)
            held.pump()
        }
    }

    /** Take [peer]'s link out of the table, fail what waits on it, and shut it down. */
    private fun release(
        peer: String,
        unsubscribe: Boolean,
        why: String,
    ) {
        val held = links[peer] ?: return
        // A link that dropped says so now, before what follows: its end is not this call's doing.
        if (held.ending) return held.conclude()
        links.remove(peer)
        up.remove(peer)
        // Read before the failure forgets it: Android still owes the operation's answer.
        val busy = held.busy
        held.fail(RadioError(RadioErrorKind.DISCONNECTED, why))
        held.shut(unsubscribe, busy)
    }

    /** One GATT operation, and the request it answers. */
    private sealed class Op {
        /** The MTU request that precedes a connect's answer. */
        object Mtu : Op()

        class Discover(
            val request: ULong,
        ) : Op()

        class Subscribe(
            val request: ULong,
        ) : Op()

        class Write(
            val request: ULong,
            val bytes: ByteArray,
            val withResponse: Boolean,
        ) : Op()

        /** Turning notifications off as a link closes. It answers no request. */
        object Unsubscribe : Op()
    }

    /**
     * The wait after a pairing fell to none while [op] was running: the link's end within it is
     * the device's refusal, and no end is the operator's. Each wait is its own object, so a timer
     * left from an earlier one acts on nothing.
     */
    private class Decline(
        val op: Op.Subscribe,
    ) {
        /** The failure Android answered [op] with during the wait, held until the wait is over. */
        var status: Int? = null
    }

    /**
     * One link, and what Android says of it. Every member runs on [serial]. [unbonded]: Android
     * held no bond for the peer at connect, so a pairing that begins while the link is held is
     * this link's, and a bond falling to none after it, or the link ending as it subscribes, is
     * that pairing failing. A fall that leaves the link up as it subscribes is the operator
     * declining it ([Decline]).
     */
    private inner class Held(
        val peer: String,
        val made: Boolean,
        val unbonded: Boolean,
        var connecting: ULong?,
    ) : LinkEvents {
        lateinit var link: Link
        var isUp = false
        val waiting = ArrayDeque<Op>()
        private var running: Op? = null

        /** Whether Android owes the answer to an operation. A held failure is its answer. */
        val busy get() = running != null && declining?.status == null
        private var subscribed = false
        private var keyMissing = false

        /**
         * Android began pairing while this link was held. A bond falling to none counts only after
         * it: an earlier try's pairing can fail after this link is made, and is not this link's.
         */
        private var pairingBegan = false

        /**
         * This link's pairing failed: Android said so, after it said the pairing began, or the
         * link ended while its subscription waited for an answer.
         */
        private var pairingFailed = false

        /**
         * Whether a failed pairing explains a failure now: only while the phone still holds no
         * bond, since Android may pair again on the same link and bond.
         */
        private val unpaired get() = pairingFailed && !stack.bonded(peer)

        /** The last wait a fall to none started, until it runs out or Android pairs again. */
        private var decline: Decline? = null

        /** The wait in progress: its subscription is still the one running. */
        private val declining get() = decline?.takeIf { it.op === running }

        /** The MTU Android last reported, which the link has once it is up. */
        private var size = MIN_MTU

        /** Shutting down: out of the table, and waiting only to let go of Android's client. */
        private var closing = false

        /** What a closing link does at Android's next answer ([step]). */
        private var next: (() -> Unit)? = null
        private var disconnecting = false
        private var closed = false

        /** Dropped, and waiting on Android's word about the bond before saying so. */
        var ending = false
            private set
        private var endStatus = Statuses.SUCCESS

        private val current get() = links[peer] === this

        /** Start the next operation when none is running. */
        fun pump() {
            while (running == null && !ending) {
                val op = waiting.removeFirstOrNull() ?: return
                val started =
                    when (op) {
                        Op.Mtu -> link.requestMtu(WANTED_MTU)
                        is Op.Discover -> link.discover()
                        is Op.Subscribe -> link.subscribe(true)
                        is Op.Write -> link.write(op.bytes, op.withResponse)
                        Op.Unsubscribe -> link.subscribe(false)
                    }
                if (started) running = op else finish(op, RadioError(RadioErrorKind.OTHER, "Android would not start ${name(op)}"))
            }
        }

        /** Answer [op]'s request: done, or [error]. */
        private fun finish(
            op: Op,
            error: RadioError?,
        ) {
            val outcome = if (error == null) Completion.Done else Completion.Failed(error)
            when (op) {
                // The link keeps the smallest MTU when Android would not ask for more.
                Op.Mtu -> {
                    rise()
                }

                is Op.Discover -> {
                    answer(op.request, outcome)
                }

                is Op.Subscribe -> {
                    if (error == null) subscribed = true
                    answer(op.request, outcome)
                }

                is Op.Write -> {
                    answer(op.request, outcome)
                }

                Op.Unsubscribe -> {}
            }
        }

        /** The connect is answered: the link is up at the MTU noted. */
        private fun rise() {
            val request = connecting ?: return
            connecting = null
            isUp = true
            up[peer] = size
            answer(request, Completion.Connected(made))
        }

        /** The running operation answered [status], for [expected]. Anything else is not its answer. */
        private fun answered(
            expected: Class<out Op>,
            status: Int,
            done: (Op) -> RadioError?,
        ) {
            // A closing link waits on an answer at a time: an operation in flight when it
            // closed, then its unsubscription. Past those it disconnects.
            if (closing) return (next ?: ::disconnect)()
            if (!current || ending) return
            val op = running?.takeIf { expected.isInstance(it) } ?: return
            running = null
            val error = if (status == Statuses.SUCCESS) done(op) else Statuses.request(name(op), status, keyMissing, unpaired)
            finish(op, error)
            pump()
        }

        /** Fail every request waiting on this link. */
        fun fail(error: RadioError) {
            connecting?.let { answer(it, Completion.Failed(error)) }
            connecting = null
            val ops = listOfNotNull(running) + waiting
            running = null
            waiting.clear()
            ops.forEach { op ->
                when (op) {
                    is Op.Discover -> {
                        answer(op.request, Completion.Failed(error))
                    }

                    is Op.Subscribe -> {
                        answer(op.request, Completion.Failed(error))
                    }

                    is Op.Write -> {
                        answer(op.request, Completion.Failed(error))
                    }

                    Op.Mtu, Op.Unsubscribe -> {}
                }
            }
        }

        /**
         * Let go of the link: notifications off when asked and possible, then the disconnect,
         * then the client. Android confirms each step, and a step it never confirms is given
         * [STEP_WITHIN_MS] so the client is not kept. Android runs one operation at a time and
         * refuses another meanwhile, so when one was in flight ([busy]) its answer is a step too.
         */
        fun shut(
            unsubscribe: Boolean,
            busy: Boolean,
        ) {
            val wasUp = isUp
            closing = true
            isUp = false
            when {
                !(wasUp && unsubscribe && subscribed) -> disconnect()
                busy -> step { unsubscribe() }
                else -> unsubscribe()
            }
        }

        private fun unsubscribe() {
            if (link.subscribe(false)) step { disconnect() } else disconnect()
        }

        /** Do [then] at Android's next answer, or after [STEP_WITHIN_MS] without one. */
        private fun step(then: () -> Unit) {
            var taken = false
            val once = {
                if (!taken) {
                    taken = true
                    next = null
                    then()
                }
            }
            next = once
            serial.later(STEP_WITHIN_MS, once)
        }

        private fun disconnect() {
            if (disconnecting || closed) return
            disconnecting = true
            link.disconnect()
            serial.later(STEP_WITHIN_MS) { end() }
        }

        private fun end() {
            if (closed) return
            closed = true
            link.close()
        }

        override fun connected() =
            serial.run {
                if (!current || connecting == null) return@run
                waiting.addFirst(Op.Mtu)
                pump()
            }

        override fun disconnected(status: Int) =
            serial.run {
                if (closing) return@run end()
                if (!current || ending) return@run
                ending = true
                endStatus = status
                up.remove(peer)
                // Android pairs as the phone subscribes, and may never say so. Any status counts
                // but a timeout, 0 included: Android 13 gives it for the device's end.
                if (unbonded && running is Op.Subscribe && !Statuses.timedOut(status)) pairingFailed = true
                val unexplained = status != Statuses.SUCCESS && !keyMissing && stack.bonded(peer)
                if (unexplained) serial.later(BOND_WORD_WITHIN_MS) { conclude() } else conclude()
            }

        /** Report the link's end, once, and let go of Android's client. */
        fun conclude() {
            if (!current || !ending) return
            links.remove(peer)
            val wasUp = isUp
            isUp = false
            val error = Statuses.end(endStatus, keyMissing, unpaired)
            ends[peer] = error
            // A link that was up dropped. One that never rose only failed its connect.
            if (wasUp) sink?.dropped(peer, error)
            fail(error)
            end()
        }

        override fun mtu(
            size: Int,
            status: Int,
        ) = serial.run {
            if (closing || !current || ending) return@run
            if (status == Statuses.SUCCESS) this.size = size.coerceAtLeast(MIN_MTU)
            if (isUp) up[peer] = this.size
            // Android also reports an MTU the peer asked for, which answers no request of ours.
            if (running !== Op.Mtu) return@run
            // A failed request is most often the first word of a link that is ending, so the
            // connect waits for that end, and rises at the smallest MTU when none comes.
            if (status == Statuses.SUCCESS) settle() else serial.later(MTU_END_WITHIN_MS) { settle() }
        }

        /** The MTU request is over: answer the connect, unless the link ended meanwhile. */
        private fun settle() {
            if (closing || !current || ending || running !== Op.Mtu) return
            running = null
            rise()
            pump()
        }

        override fun discovered(status: Int) =
            serial.run {
                answered(Op.Discover::class.java, status) {
                    if (link.finds()) null else RadioError(RadioErrorKind.NO_SERVICE, "$peer offers no wartui link service")
                }
            }

        override fun subscribed(status: Int) =
            serial.run {
                val wait = declining
                // Android may fail the write and only then say the link ended, so a failure waits
                // for that end too.
                if (wait != null && status != Statuses.SUCCESS && unpaired) wait.status = status else subscriptionAnswered(status)
            }

        private fun subscriptionAnswered(status: Int) = answered(Op.Subscribe::class.java, status) { null }

        override fun written(status: Int) = serial.run { answered(Op.Write::class.java, status) { null } }

        override fun notified(bytes: ByteArray) =
            serial.run {
                if (current && !closing) sink?.notified(peer, bytes)
            }

        override fun keyMissing() =
            serial.run {
                keyMissing = true
                conclude()
            }

        // Says nothing of this pairing, whose end is what tells how it went. It ends an earlier one's wait.
        override fun pairing() =
            serial.run {
                // A bond Android held at connect is not this link's pairing.
                if (!current || closing || !unbonded) return@run
                pairingBegan = true
                val held = declining?.status
                decline = null
                // Android answered the subscription and will not again, whatever this pairing
                // makes. So a held failure is answered now, as the failed pairing's.
                if (held != null) subscriptionAnswered(held)
            }

        // Answers nothing yet: the link's end may follow and say the device refused the phone.
        override fun pairingFailed() =
            serial.run {
                // Only a pairing this link saw begin, so only on a link that held no bond at connect.
                if (!current || closing || !pairingBegan) return@run
                pairingFailed = true
                val op = running as? Op.Subscribe ?: return@run
                if (ending || declining != null) return@run
                val wait = Decline(op)
                decline = wait
                serial.later(DECLINE_END_WITHIN_MS) { declined(wait) }
            }

        /** [wait] ran out with the link up: the operator declined, unless the phone has bonded since. */
        private fun declined(wait: Decline) {
            if (closing || !current || ending || declining !== wait) return
            decline = null
            val status = wait.status
            if (unpaired) {
                running = null
                finish(wait.op, Statuses.pairingNotAccepted(name(wait.op), status))
                pump()
            } else if (status != null) {
                subscriptionAnswered(status)
            }
        }

        private fun name(op: Op) =
            when (op) {
                Op.Mtu -> "the MTU request"
                is Op.Discover -> "service discovery"
                is Op.Subscribe -> "the subscription to Up"
                is Op.Write -> "the write to Down"
                Op.Unsubscribe -> "the end of the subscription"
            }
    }

    companion object {
        /** The smallest ATT MTU, which a link has until Android reports another. */
        const val MIN_MTU = 23

        /** The largest ATT MTU. Android settles on what both ends take. */
        const val WANTED_MTU = 517

        /** How long a closing link waits on Android to confirm a step. */
        const val STEP_WITHIN_MS = 1_000L

        /** How long Android has to refuse a scan it took the call for. */
        const val SCAN_START_WITHIN_MS = 250L

        /** How long a connect whose MTU request failed waits for the link to end. */
        const val MTU_END_WITHIN_MS = 500L

        /** How long a bonded peer's dropped link waits on Android's word that the peer refused the bond. */
        const val BOND_WORD_WITHIN_MS = 500L

        /** How long after a pairing falls to none the link's end may still say the device refused it. */
        const val DECLINE_END_WITHIN_MS = 500L
    }
}
