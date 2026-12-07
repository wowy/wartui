package racing.deadbear.wartui.socket

import java.io.FileDescriptor

/** A USB device attached to the phone, as [UsbStack] names it. */
data class UsbPort(
    val name: String,
    val vid: Int,
    val pid: Int,
)

/** A device the app holds open. Its descriptor is good until [close]. */
interface OpenUsb {
    val descriptor: FileDescriptor

    fun close()
}

/** What the gate asks of Android's USB host API, so a test can stand in for it. */
interface UsbStack {
    fun attached(): List<UsbPort>

    fun hasPermission(port: UsbPort): Boolean

    /** Ask the operator. The answer arrives later, at [UsbGate.answered]. */
    fun requestPermission(port: UsbPort)

    /** Open [port], or nothing when Android will not. */
    fun open(port: UsbPort): OpenUsb?
}

/** What the gate answers a request for a device. */
sealed interface UsbAnswer {
    /** The device, open. Whoever takes it closes it. */
    data class Granted(
        val device: OpenUsb,
    ) : UsbAnswer

    data class Refused(
        val why: Refusal,
        val text: String,
    ) : UsbAnswer
}

/**
 * Decides what a request for the bridge's USB device gets, and asks Android for permission.
 *
 * It answers at once and never waits on the operator: wartui's ports must return promptly, and
 * its transport asks again on its next sweep. So a request that needs permission starts the
 * dialog and is refused as pending, and the request after the operator answers gets the device.
 *
 * It never claims or releases an interface. A claim belongs to the open file, which the binary
 * shares, so the binary's claim would be released under it.
 */
class UsbGate(
    private val stack: UsbStack,
) {
    /** Devices with a permission dialog showing, so a second request does not stack a second. */
    private val asked = HashSet<String>()

    /** Devices the operator refused. A refusal holds until the device is plugged in again. */
    private val denied = HashSet<String>()

    /** Whether another of Android's dialogs is up ([hold]). */
    private var held = false

    /** Devices to ask for when the hold ends. */
    private val waiting = LinkedHashSet<UsbPort>()

    /**
     * Keep the permission dialog back until [release]. Android opens it in a task of its own,
     * so a dialog of the app's that opens after it leaves it behind the app, alive and out of
     * reach, and the device pending until it is unplugged.
     */
    @Synchronized
    fun hold() {
        held = true
    }

    /** The other dialog is answered: ask for every device a request or a plug wanted meanwhile. */
    @Synchronized
    fun release() {
        held = false
        waiting.forEach(stack::requestPermission)
        waiting.clear()
    }

    /** What to tell of each granted device's unplugging, by the device, until it is closed. */
    private val unplugs = HashMap<String, MutableList<() -> Unit>>()

    /**
     * Answer wartui's request for the device with these ids. [unplugged] is called once if a
     * device granted here is unplugged before it is closed: what was granted is dead then, and
     * wartui must be told, since the device comes back as another.
     */
    @Synchronized
    fun request(
        vid: Int,
        pid: Int,
        unplugged: () -> Unit = {},
    ): UsbAnswer {
        val matching = stack.attached().filter { it.vid == vid && it.pid == pid }
        val port =
            when (matching.size) {
                0 -> return refused(Refusal.NoDevice, "no CH343 is attached to the phone")

                1 -> matching.single()

                else -> return refused(
                    Refusal.Several,
                    "${matching.size} CH343s are attached to the phone: leave one bridge plugged in",
                )
            }
        if (!stack.hasPermission(port)) {
            if (port.name in denied) {
                return refused(
                    Refusal.PermissionDenied,
                    "Android was told not to let wartui use the bridge: unplug it and plug it back in to be asked again",
                )
            }
            ask(port)
            return refused(Refusal.PermissionPending, "Android is asking to let wartui use the bridge: allow it on the phone")
        }
        val device =
            stack.open(port)
                ?: return refused(Refusal.OpenFailed, "Android could not open the bridge's USB device")
        unplugs.getOrPut(port.name) { ArrayList() }.add(unplugged)
        return UsbAnswer.Granted(
            object : OpenUsb {
                override val descriptor = device.descriptor

                override fun close() {
                    closed(port.name, unplugged)
                    device.close()
                }
            },
        )
    }

    @Synchronized
    private fun closed(
        name: String,
        unplugged: () -> Unit,
    ) {
        val listeners = unplugs[name] ?: return
        listeners.remove(unplugged)
        if (listeners.isEmpty()) unplugs.remove(name)
    }

    /** Ask for the one attached device's permission ahead of a request, so the first finds it. */
    @Synchronized
    fun prepare(
        vid: Int,
        pid: Int,
    ) {
        val port = stack.attached().singleOrNull { it.vid == vid && it.pid == pid } ?: return
        if (!stack.hasPermission(port) && port.name !in denied) ask(port)
    }

    /** The operator answered the dialog for the device named [name]. */
    @Synchronized
    fun answered(
        name: String,
        granted: Boolean,
    ) {
        asked.remove(name)
        if (granted) denied.remove(name) else denied.add(name)
    }

    /** The device named [name] was unplugged. Its next plug is asked afresh. */
    @Synchronized
    fun detached(name: String) {
        asked.remove(name)
        denied.remove(name)
        waiting.removeIf { it.name == name }
        unplugs.remove(name)?.forEach { it() }
    }

    private fun ask(port: UsbPort) {
        if (!asked.add(port.name)) return
        if (held) waiting.add(port) else stack.requestPermission(port)
    }

    private fun refused(
        why: Refusal,
        text: String,
    ) = UsbAnswer.Refused(why, text)
}
