package racing.deadbear.wartui.source

import kotlinx.coroutines.flow.Flow
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.WifiResult
import racing.deadbear.wartui.core.WifiTally

/**
 * Android's Wi-Fi scan throttle, which only the operator can turn off, in Developer options. An
 * app can read it but neither change it nor hear when it changes, so a reader reads it again
 * whenever it may have moved.
 */
interface ScanThrottle {
    /** Whether Android holds this app to about 4 scans every 2 minutes. */
    fun throttled(): Boolean

    /** Whether Developer options show in the phone's settings, where the throttle's switch is. */
    fun developerOptionsOn(): Boolean
}

/** The phone's Wi-Fi scanner. It names no Android type, so the pump's rules run in a JVM test. */
interface WifiScanner : ScanThrottle {
    /** Whether the phone has Wi-Fi at all. */
    val hasWifi: Boolean

    /** Ask for a scan of every band. False when Android refuses it, as it does one asked too often. */
    fun startScan(): Boolean

    /** The scan results Android holds, earlier scans' included. */
    fun results(): List<PlatformScan>

    /**
     * Each results broadcast while collected, whoever's scan it ends: whether the results were
     * updated, which is false when the scan failed or was throttled.
     */
    fun scanDone(): Flow<Boolean>

    /** Whether a scan can run: false with Wi-Fi off and its scanning off too. */
    fun scanAvailable(): Flow<Boolean>

    /** Whether location services are on. With them off, Android gives no results. */
    fun locationEnabled(): Flow<Boolean>

    /** The bands the phone hears, as a source names its capabilities: `2.4 5 6 GHz`. */
    fun bands(): String
}

/**
 * One scan result as the platform gave it, in this package's terms rather than Android's.
 * [timestampMicros] is when it was last heard, on the phone's monotonic clock. Its arrays compare
 * by content, so tests build and compare these.
 */
class PlatformScan(
    val bssid: String,
    val ssidBytes: ByteArray,
    val capabilities: String,
    val frequencyMhz: Int,
    val level: Int,
    val timestampMicros: Long,
    val rcoi: ByteArray?,
) {
    override fun equals(other: Any?): Boolean =
        other is PlatformScan &&
            bssid == other.bssid &&
            ssidBytes.contentEquals(other.ssidBytes) &&
            capabilities == other.capabilities &&
            frequencyMhz == other.frequencyMhz &&
            level == other.level &&
            timestampMicros == other.timestampMicros &&
            rcoi.contentEquals(other.rcoi)

    override fun hashCode(): Int = 31 * bssid.hashCode() + timestampMicros.hashCode()

    /** Names no BSSID and no SSID, which name a real network. */
    override fun toString(): String = "PlatformScan(frequencyMhz=$frequencyMhz, level=$level, timestampMicros=$timestampMicros)"
}

/** The binding's `WifiFeed`, which a JVM test cannot construct, as the pump writes to it. */
interface WifiSink {
    fun push(results: List<WifiResult>): WifiTally

    fun report(state: SourceReport)

    /** Whether the running capture wants the scanner scanning. */
    fun scanning(): Boolean

    /** Waits until [scanning] differs from [was], and returns it. */
    suspend fun nextScanning(was: Boolean): Boolean
}
