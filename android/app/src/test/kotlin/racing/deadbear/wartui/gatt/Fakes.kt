package racing.deadbear.wartui.gatt

import racing.deadbear.wartui.core.Completion
import racing.deadbear.wartui.core.Heard
import racing.deadbear.wartui.core.LinkUuids
import racing.deadbear.wartui.core.RadioError
import racing.deadbear.wartui.core.RadioInterface

/** The UUIDs a test's driver is made for. The id is the 16-bit UUID of a test's service data. */
val UUIDS =
    LinkUuids(
        service = "f2410001-0000-4000-8000-000000000001",
        up = "f2410002-0000-4000-8000-000000000001",
        down = "f2410003-0000-4000-8000-000000000001",
        id = 0xFE10u,
    )

/** A peer's address, from the range no real device is given. */
const val PEER = "02:00:5E:10:44:C0"

/** A [Serial] a test steps by hand: tasks run in order when [drain] is called. */
class ManualSerial : Serial {
    private val ready = ArrayDeque<() -> Unit>()
    private val delayed = ArrayList<Pair<Long, () -> Unit>>()
    private var now = 0L

    override fun run(task: () -> Unit) {
        ready.addLast(task)
    }

    override fun later(
        ms: Long,
        task: () -> Unit,
    ) {
        delayed.add(now + ms to task)
    }

    /** Run every task that is ready, and those they make ready. */
    fun drain() {
        while (true) (ready.removeFirstOrNull() ?: return)()
    }

    /** Let [ms] pass, running what comes due. */
    fun advance(ms: Long) {
        now += ms
        val due = delayed.filter { it.first <= now }
        delayed.removeAll(due)
        due.forEach { ready.addLast(it.second) }
        drain()
    }
}

/** A link a test scripts: it records what it was asked, and the test raises its events. */
class FakeLink(
    val peer: String,
    val events: LinkEvents,
) : Link {
    val asked = ArrayList<String>()

    /** What the next operations answer when started. An operation named here does not start. */
    val refuses = HashSet<String>()
    var finds = true

    private fun start(what: String): Boolean {
        asked.add(what)
        return what.substringBefore(' ') !in refuses
    }

    override fun requestMtu(size: Int) = start("mtu $size")

    override fun discover() = start("discover")

    override fun finds() = finds

    override fun subscribe(enable: Boolean) = start(if (enable) "subscribe" else "unsubscribe")

    override fun write(
        bytes: ByteArray,
        withResponse: Boolean,
    ) = start("write ${bytes.joinToString("") { "%02x".format(it) }} ${if (withResponse) "request" else "command"}")

    override fun disconnect() {
        asked.add("disconnect")
    }

    override fun close() {
        asked.add("close")
    }
}

/** Android's Bluetooth, scripted. */
class FakeStack : Stack {
    var unusable: RadioError? = null
    val known = HashSet<String>()
    val listed = ArrayList<Listed>()
    val linked = HashSet<String>()
    val bonded = HashSet<String>()
    var scanFailure: RadioError? = null
    var scan: ((Advert) -> Unit)? = null

    /** Android's later word that the scan did not start, as the driver asked to hear it. */
    var scanFailed: ((Int) -> Unit)? = null
    val calls = ArrayList<String>()

    /** Every link made, oldest first. */
    val links = ArrayList<FakeLink>()

    /** Addresses Android has no device for. */
    val absent = HashSet<String>()

    override fun unusable() = unusable

    override fun knows(peer: String) = peer in known

    override fun listed(): List<Listed> = listed

    override fun linked(peer: String) = peer in linked

    override fun bonded(peer: String) = peer in bonded

    override fun startScan(
        heard: (Advert) -> Unit,
        failed: (Int) -> Unit,
    ): RadioError? {
        calls.add("startScan")
        scanFailure?.let { return it }
        scan = heard
        scanFailed = failed
        return null
    }

    override fun stopScan() {
        calls.add("stopScan")
        scan = null
        scanFailed = null
    }

    override fun connect(
        peer: String,
        uuids: LinkUuids,
        events: LinkEvents,
    ): Link? {
        if (peer in absent) return null
        return FakeLink(peer, events).also { links.add(it) }
    }
}

/** What a driver reported, in order, as text a test compares. */
class RecordingSink : RadioInterface {
    val reports = ArrayList<String>()

    override fun completed(
        request: ULong,
        outcome: Completion,
    ) {
        val text =
            when (outcome) {
                Completion.Done -> "Done"
                is Completion.Recalled -> "Recalled(${outcome.known})"
                is Completion.Known -> "Known(${outcome.bridges.joinToString { describe(it) }})"
                is Completion.Connected -> "Connected(made=${outcome.made})"
                is Completion.Picked -> "Picked(${outcome.device?.let { describe(it) }})"
                is Completion.Failed -> "Failed(${outcome.error.kind})"
            }
        reports.add("$request $text")
    }

    override fun heard(device: Heard) {
        reports.add("heard ${describe(device)}")
    }

    override fun notified(
        peer: String,
        bytes: ByteArray,
    ) {
        reports.add("notified $peer ${bytes.joinToString("") { "%02x".format(it) }}")
    }

    override fun dropped(
        peer: String,
        error: RadioError,
    ) {
        reports.add("dropped $peer ${error.kind}")
    }

    override fun devicesChanged() {
        reports.add("devicesChanged")
    }

    private fun describe(device: Heard): String {
        val id = device.id?.joinToString("") { "%02x".format(it) }
        return "${device.peer} id=$id name=${device.name} live=${device.live}"
    }
}
