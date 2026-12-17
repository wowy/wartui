package racing.deadbear.wartui.source

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.location.LocationManager
import android.net.wifi.ScanResult
import android.net.wifi.WifiManager
import android.provider.Settings
import android.util.Log
import androidx.core.content.ContextCompat
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.distinctUntilChanged

/**
 * [WifiScanner] on the platform's `WifiManager`.
 *
 * Android hands an app scan results only while it holds precise location and location services
 * are on. Without either, a scan is refused and the results are empty, with no exception; a
 * [SecurityException] comes only from a grant revoked mid-call, and reads the same: refused, or
 * no results.
 *
 * Each broadcast is the system's alone to send, so its receiver is not exported: the system still
 * reaches it, and no other app can. Android does not replay a sticky broadcast to such a receiver
 * as it registers, so the registration's own answer gives the current value.
 */
class AndroidWifiScanner(
    private val context: Context,
) : WifiScanner {
    private val wifi: WifiManager? = context.getSystemService(WifiManager::class.java)

    private val location: LocationManager? = context.getSystemService(LocationManager::class.java)

    override val hasWifi: Boolean =
        wifi != null && context.packageManager.hasSystemFeature(PackageManager.FEATURE_WIFI)

    override fun startScan(): Boolean {
        val wifi = wifi ?: return false
        return try {
            // Deprecated with no replacement: a foreground app's scans are throttled, not refused.
            @Suppress("DEPRECATION")
            wifi.startScan()
        } catch (e: SecurityException) {
            Log.w(TAG, "a Wi-Fi scan was refused (${e::class.simpleName})")
            false
        }
    }

    override fun results(): List<PlatformScan> {
        val wifi = wifi ?: return emptyList()
        val results =
            try {
                wifi.scanResults
            } catch (e: SecurityException) {
                Log.w(TAG, "the Wi-Fi scan results were refused (${e::class.simpleName})")
                return emptyList()
            }
        return results.map(::platformScan)
    }

    override fun scanDone(): Flow<Boolean> =
        broadcasts(IntentFilter(WifiManager.SCAN_RESULTS_AVAILABLE_ACTION)) { intent ->
            intent.getBooleanExtra(WifiManager.EXTRA_RESULTS_UPDATED, false)
        }

    /**
     * Sticky, so the flow starts with the current value. With none at registration, as while the
     * Wi-Fi service starts or on a phone whose build sends none, it starts available: with no word
     * from Android the pump scans, and a refused scan reads as waiting. Starting with nothing would
     * hold the pump from scanning and from reporting at all.
     */
    override fun scanAvailable(): Flow<Boolean> =
        broadcasts(IntentFilter(WifiManager.ACTION_WIFI_SCAN_AVAILABILITY_CHANGED), noSticky = { true }) { intent ->
            intent.getBooleanExtra(WifiManager.EXTRA_SCAN_AVAILABLE, true)
        }.distinctUntilChanged()

    override fun locationEnabled(): Flow<Boolean> =
        broadcasts(IntentFilter(LocationManager.MODE_CHANGED_ACTION), first = { location?.isLocationEnabled == true }) {
            location?.isLocationEnabled == true
        }.distinctUntilChanged()

    override fun throttled(): Boolean = wifi?.isScanThrottleEnabled ?: false

    override fun developerOptionsOn(): Boolean =
        Settings.Global.getInt(context.contentResolver, Settings.Global.DEVELOPMENT_SETTINGS_ENABLED, 0) != 0

    override fun bands(): String {
        val wifi = wifi ?: return ""
        val bands =
            listOfNotNull(
                "2.4".takeIf { wifi.is24GHzBandSupported },
                "5".takeIf { wifi.is5GHzBandSupported },
                "6".takeIf { wifi.is6GHzBandSupported },
            )
        return if (bands.isEmpty()) "" else bands.joinToString(" ", postfix = " GHz")
    }

    /**
     * [read] of each broadcast matching [filter] while collected, after [first] when given, and
     * after the last sticky one, which registering returns, or [noSticky] when given and there is
     * none.
     */
    private fun <T> broadcasts(
        filter: IntentFilter,
        first: (() -> T)? = null,
        noSticky: (() -> T)? = null,
        read: (Intent) -> T,
    ): Flow<T> =
        callbackFlow {
            val receiver =
                object : BroadcastReceiver() {
                    override fun onReceive(
                        context: Context,
                        intent: Intent,
                    ) {
                        trySend(read(intent))
                    }
                }
            first?.let { trySend(it()) }
            val sticky = ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
            when {
                sticky != null -> trySend(read(sticky))
                noSticky != null -> trySend(noSticky())
            }
            awaitClose { context.unregisterReceiver(receiver) }
        }

    private companion object {
        const val TAG = "wartui"

        /** The roaming consortium element's ID (IEEE 802.11, 9.4.2.95). */
        const val ROAMING_CONSORTIUM = 111

        fun platformScan(result: ScanResult): PlatformScan =
            PlatformScan(
                bssid = result.BSSID.orEmpty(),
                ssidBytes = result.wifiSsid?.bytes ?: ByteArray(0),
                capabilities = result.capabilities.orEmpty(),
                frequencyMhz = result.frequency,
                level = result.level,
                timestampMicros = result.timestamp,
                rcoi = roamingConsortium(result),
            )

        fun roamingConsortium(result: ScanResult): ByteArray? {
            val element = result.informationElements.firstOrNull { it.id == ROAMING_CONSORTIUM } ?: return null
            val body = element.bytes.duplicate()
            return ByteArray(body.remaining()).also { body.get(it) }
        }
    }
}
