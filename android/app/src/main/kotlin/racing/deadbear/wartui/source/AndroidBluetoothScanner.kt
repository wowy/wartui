package racing.deadbear.wartui.source

import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.util.Log
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import racing.deadbear.wartui.platform.broadcasts
import racing.deadbear.wartui.platform.location.locationServices
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * [BluetoothScanner] on the platform's `BluetoothLeScanner`.
 *
 * **The filters are what keep a scan going with the screen off**: Android suspends one with none.
 * They ask for the presence of a data type rather than a value, one filter for each type of
 * [ADVERTISED_TYPES], so between them they pass every advertiser that sends any of those.
 *
 * It takes legacy advertisements alone, Android's default.
 *
 * Bluetooth can go off, or a grant be revoked, between the pump's check and any call here. The
 * platform then has no scanner or throws, and each reads as a scan that failed or as bonded devices
 * that cannot be read, so the lint for an unchecked permission is off. No address, no name and no
 * exception's message reaches the log.
 */
@SuppressLint("MissingPermission")
class AndroidBluetoothScanner(
    private val context: Context,
) : BluetoothScanner {
    private val adapter: BluetoothAdapter? = context.getSystemService(BluetoothManager::class.java)?.adapter

    private val lost = AtomicLong()

    /** Whether the last read of the bonded devices failed, so a run of failures logs one line. */
    private val bondedUnread = AtomicBoolean()

    override val hasBluetooth: Boolean =
        adapter != null && context.packageManager.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE)

    // Exported, since the Bluetooth stack may send this from a process of its own, which Android
    // does not count as the system. Only the stack may send the action.
    override fun bluetoothOn(): Flow<Boolean> =
        context
            .broadcasts(IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED), first = ::isOn, exported = true) { isOn() }
            .distinctUntilChanged()

    private fun isOn(): Boolean = adapter?.isEnabled == true

    override fun locationEnabled(): Flow<Boolean> = context.locationServices()

    override fun bonded(): Set<String>? =
        try {
            val devices = adapter?.bondedDevices?.mapTo(HashSet()) { it.address.uppercase() }
            // Android gives an empty set while Bluetooth is not on, whatever is bonded.
            if (devices == null || (devices.isEmpty() && !isOn())) {
                bondedNotRead("Bluetooth is off or gave none")
            } else {
                bondedUnread.set(false)
                devices
            }
        } catch (e: SecurityException) {
            bondedNotRead("${e::class.simpleName}")
        }

    /** Null, for [bonded] to give. The pump asks four times a second, so only the first is logged. */
    private fun bondedNotRead(why: String): Set<String>? {
        if (!bondedUnread.getAndSet(true)) Log.w(TAG, "the bonded devices could not be read ($why)")
        return null
    }

    override fun scan(mode: BluetoothScanMode): Flow<BluetoothScanEvent> =
        callbackFlow {
            val callback =
                object : ScanCallback() {
                    override fun onScanResult(
                        callbackType: Int,
                        result: ScanResult,
                    ) = heard(result)

                    override fun onBatchScanResults(results: List<ScanResult>) = results.forEach(::heard)

                    private fun heard(result: ScanResult) {
                        val sent = trySend(BluetoothScanEvent.Heard(platformAdvert(result)))
                        // One that arrives as the scan stops was not lost to a full buffer.
                        if (sent.isFailure && !sent.isClosed) lost.incrementAndGet()
                    }

                    override fun onScanFailed(errorCode: Int) {
                        Log.w(TAG, "the Bluetooth scan failed with Android's scan error $errorCode")
                        trySend(BluetoothScanEvent.Failed(tooOften = errorCode == SCAN_FAILED_SCANNING_TOO_FREQUENTLY))
                        // Closed too, so a failure that finds the buffer full still ends the flow.
                        close()
                    }
                }
            if (!start(mode, callback)) {
                trySend(BluetoothScanEvent.Failed(tooOften = false))
                close()
            }
            awaitClose { stop(callback) }
        }.buffer(HELD)

    override fun dropped(): Long = lost.get()

    /** Whether the scan's start was taken. Android refuses one later through the callback. */
    private fun start(
        mode: BluetoothScanMode,
        callback: ScanCallback,
    ): Boolean {
        // None while Bluetooth is off.
        val scanner = adapter?.bluetoothLeScanner ?: return false
        val settings = ScanSettings.Builder().setScanMode(scanModeOf(mode)).build()
        return try {
            scanner.startScan(FILTERS, settings, callback)
            true
        } catch (e: SecurityException) {
            Log.w(TAG, "a Bluetooth scan was refused (${e::class.simpleName})")
            false
        } catch (e: IllegalStateException) {
            Log.w(TAG, "a Bluetooth scan did not start (${e::class.simpleName})")
            false
        }
    }

    private fun stop(callback: ScanCallback) {
        try {
            adapter?.bluetoothLeScanner?.stopScan(callback)
        } catch (e: SecurityException) {
            Log.w(TAG, "the Bluetooth scan's stop was refused (${e::class.simpleName})")
        } catch (e: IllegalStateException) {
            // Bluetooth went off under the scan, which ended it.
            Log.w(TAG, "the Bluetooth scan was already stopped (${e::class.simpleName})")
        }
    }

    private companion object {
        const val TAG = "wartui"

        /** Several seconds of a busy room's advertisements, and the pump reads four times a second. */
        const val HELD = 1024

        val FILTERS: List<ScanFilter> = ADVERTISED_TYPES.map { ScanFilter.Builder().setAdvertisingDataType(it).build() }

        fun scanModeOf(mode: BluetoothScanMode): Int =
            when (mode) {
                BluetoothScanMode.Balanced -> ScanSettings.SCAN_MODE_BALANCED
                BluetoothScanMode.LowLatency -> ScanSettings.SCAN_MODE_LOW_LATENCY
            }

        fun platformAdvert(result: ScanResult): PlatformAdvert {
            val data = result.scanRecord?.advertisingDataMap.orEmpty()
            return PlatformAdvert(
                address = result.device.address,
                name = advertisedName(data),
                companyId = advertisedCompany(data),
                rssi = result.rssi,
                timestampMicros = result.timestampNanos / NANOS_PER_MICRO,
            )
        }

        const val NANOS_PER_MICRO = 1_000L
    }
}
