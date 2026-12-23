package racing.deadbear.wartui.gatt

import racing.deadbear.wartui.core.LinkUuids
import racing.deadbear.wartui.core.RadioError

/** An advertisement. [serviceData] is keyed by 16-bit UUID. */
class Advert(
    val peer: String,
    val name: String?,
    val serviceData: Map<Int, ByteArray>,
)

/** A device Android lists as bonded or connected. */
data class Listed(
    val peer: String,
    val name: String?,
)

/**
 * What [GattDriver] asks of Android's Bluetooth, so a test can stand in for it.
 *
 * Android answers on threads of its own. An implementation may call [LinkEvents] and a scan's
 * listener from any thread: the driver moves each onto its [Serial].
 */
interface Stack {
    /** Why Bluetooth cannot be used now, or nothing when it can. */
    fun unusable(): RadioError?

    /** Whether a connect goes to [peer] without a scan first: this phone holds a bond with it. */
    fun knows(peer: String): Boolean

    /** The devices Android holds a bond with or a link to. */
    fun listed(): List<Listed>

    /** Whether Android holds a link to [peer] now, whoever made it. */
    fun linked(peer: String): Boolean

    /** Whether this phone holds a bond with [peer]. */
    fun bonded(peer: String): Boolean

    /**
     * Scan with no filter. The failure when the scan did not start, as far as Android says at
     * once: a scan it refuses later is told to [failed], with its scan error. A scan that would
     * hear nothing for want of the phone's location is not started, and fails here too.
     */
    fun startScan(
        heard: (Advert) -> Unit,
        failed: (Int) -> Unit,
    ): RadioError?

    fun stopScan()

    /** Start a link to [peer], or nothing when Android has no such device. */
    fun connect(
        peer: String,
        uuids: LinkUuids,
        events: LinkEvents,
    ): Link?
}

/**
 * One link to a peer: one `BluetoothGatt`. Each method that returns a `Boolean` starts one
 * operation and says whether it started. Its result is the [LinkEvents] call named beside it,
 * and Android runs one operation at a time.
 */
interface Link {
    /** Answers [LinkEvents.mtu]. */
    fun requestMtu(size: Int): Boolean

    /** Answers [LinkEvents.discovered]. */
    fun discover(): Boolean

    /** Whether the services discovered hold the link service with its Up and Down. */
    fun finds(): Boolean

    /** Turn Up's notifications on or off, at this end and at the peer. Answers [LinkEvents.subscribed]. */
    fun subscribe(enable: Boolean): Boolean

    /** Write to Down. Answers [LinkEvents.written]. */
    fun write(
        bytes: ByteArray,
        withResponse: Boolean,
    ): Boolean

    /** Ask Android to drop the link. Answers [LinkEvents.disconnected]. */
    fun disconnect()

    /** Let go of the link's client. No event follows. */
    fun close()
}

/** What a [Link] reports. A `status` is Android's GATT status, 0 for success. */
interface LinkEvents {
    fun connected()

    /** The link ended, or was never made. */
    fun disconnected(status: Int)

    fun mtu(
        size: Int,
        status: Int,
    )

    fun discovered(status: Int)

    fun subscribed(status: Int)

    fun written(status: Int)

    /** One notification from Up. */
    fun notified(bytes: ByteArray)

    /**
     * Android holds a bond for the peer, and the peer would not encrypt with it: it holds none
     * for this phone. Android says so apart from the link's end, and may say it after.
     */
    fun keyMissing()

    /**
     * Android's bond state for the peer rose to bonding: a pairing began while this link was held.
     * Android says so apart from the link's end, and may say it after.
     */
    fun pairing()

    /**
     * The pairing [pairing] told of ended with no bond: Android's bond state fell from bonding to
     * none. Android says so apart from the link's end, and may say it after.
     */
    fun pairingFailed()
}

/**
 * The queue every call and every callback of a driver runs on. Tasks run one at a time, each
 * caller's in the order it posted them, so a driver's state needs no lock.
 */
interface Serial {
    fun run(task: () -> Unit)

    /** Run [task] on the same queue, [ms] from now. */
    fun later(
        ms: Long,
        task: () -> Unit,
    )
}

/** The 16-bit UUID [uuid] is the long form of, or nothing when it is not one. */
fun shortUuid(uuid: java.util.UUID): Int? {
    // The Bluetooth base UUID, 0000xxxx-0000-1000-8000-00805f9b34fb, less its 16 bits.
    val base = java.util.UUID.fromString("00000000-0000-1000-8000-00805f9b34fb")
    val rest = uuid.mostSignificantBits and 0xFFFF_0000_FFFF_FFFFuL.toLong()
    if (rest != base.mostSignificantBits || uuid.leastSignificantBits != base.leastSignificantBits) return null
    return ((uuid.mostSignificantBits ushr 32) and 0xFFFF).toInt()
}
