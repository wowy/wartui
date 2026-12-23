package racing.deadbear.wartui.source

import kotlinx.coroutines.flow.Flow
import racing.deadbear.wartui.core.BluetoothResult
import racing.deadbear.wartui.core.SourceTally

/**
 * How hard Android listens while a scan runs. [key] names it on a bench's line.
 */
enum class BluetoothScanMode(
    val key: String,
) {
    /** Part of the time, which leaves the radio free for the link to the device. */
    Balanced("balanced"),

    /** All the time. */
    LowLatency("low_latency"),
}

/** The phone's Bluetooth scanner. It names no Android type, so the pump's rules run in a JVM test. */
interface BluetoothScanner {
    /** Whether the phone has Bluetooth LE at all. */
    val hasBluetooth: Boolean

    /** Whether Bluetooth is switched on. */
    fun bluetoothOn(): Flow<Boolean>

    /** Whether location services are on. With them off, a scan starts and hears nothing. */
    fun locationEnabled(): Flow<Boolean>

    /**
     * The addresses of the devices bonded to the phone, in upper case. Android can report one by
     * its permanent address, which names the operator's own device, so none is ever recorded. Null
     * when they cannot be read, which is not the same as none.
     */
    fun bonded(): Set<String>?

    /**
     * What a scan in [mode] hears. Collecting it starts the scan, and cancelling the collection
     * stops it. It throws nothing, and ends after a failure. Its buffer is bounded: an
     * advertisement that finds it full is lost, and [dropped] counts it.
     */
    fun scan(mode: BluetoothScanMode): Flow<BluetoothScanEvent>

    /** The advertisements lost to a full buffer since the app started. */
    fun dropped(): Long
}

/** What a scan reports. */
sealed interface BluetoothScanEvent {
    data class Heard(
        val advert: PlatformAdvert,
    ) : BluetoothScanEvent

    /** The scan did not start, or ended. [tooOften] when Android refused it as one start too many. */
    data class Failed(
        val tooOften: Boolean,
    ) : BluetoothScanEvent
}

/**
 * One advertisement as the platform gave it, in this package's terms rather than Android's. [name]
 * is the advertised name's bytes, empty when it sent none, and [companyId] the start of its
 * manufacturer data. [timestampMicros] is when it was heard, on the phone's monotonic clock. Its
 * name compares by content, so tests build and compare these.
 */
class PlatformAdvert(
    val address: String,
    val name: ByteArray,
    val companyId: UShort?,
    val rssi: Int,
    val timestampMicros: Long,
) {
    override fun equals(other: Any?): Boolean =
        other is PlatformAdvert &&
            address == other.address &&
            name.contentEquals(other.name) &&
            companyId == other.companyId &&
            rssi == other.rssi &&
            timestampMicros == other.timestampMicros

    override fun hashCode(): Int = 31 * address.hashCode() + timestampMicros.hashCode()

    /** Gives no address and no name, which are a real device's. */
    override fun toString(): String = "PlatformAdvert(companyId=$companyId, rssi=$rssi, timestampMicros=$timestampMicros)"
}

/** The binding's `BluetoothFeed`, which a JVM test cannot construct, as the pump writes to it. */
interface BluetoothSink : SourceSink {
    fun push(results: List<BluetoothResult>): SourceTally
}
