package racing.deadbear.wartui.gatt

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import androidx.core.content.IntentCompat
import racing.deadbear.wartui.core.LinkUuids
import racing.deadbear.wartui.core.RadioError
import racing.deadbear.wartui.core.RadioErrorKind
import racing.deadbear.wartui.platform.location.locationServicesOn
import racing.deadbear.wartui.platform.permissions.BLUETOOTH_PERMISSIONS
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

private const val TAG = "wartui-gatt"

/**
 * Android's reason for a bond falling to none, an int in a bond state change. The SDK does not
 * name the key: it is the platform's `EXTRA_UNBOND_REASON`, a system API. It is logged for the
 * bench, since the operator declining the phone's pairing request and the device ending the
 * pairing both fall from bonding to none, and nothing decides on it.
 */
private const val EXTRA_UNBOND_REASON = "android.bluetooth.device.extra.REASON"

/** The descriptor that turns a characteristic's notifications on at the peer. */
private val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

/**
 * Android's Bluetooth, as [GattDriver] asks for it. It decides nothing: each method is one call
 * into the platform, and each callback one event, logged with its status for the bench.
 *
 * Every call needs a permission the operator grants. [unusable] reads them, and the driver asks
 * it before each request.
 *
 * Android says some things of a device apart from any link, in broadcasts: a pairing that began,
 * one that ended with no bond, and on Android 16 a bonded peer that would not encrypt. Each
 * reaches the links made here to that device.
 */
@SuppressLint("MissingPermission")
class AndroidStack(
    private val context: Context,
) : Stack {
    private val manager: BluetoothManager? = context.getSystemService(BluetoothManager::class.java)
    private val adapter: BluetoothAdapter? = manager?.adapter

    @Volatile
    private var scan: ScanCallback? = null

    /** The links made here and not yet closed, by address, for what Android says of a device. */
    private val links = ConcurrentHashMap.newKeySet<AndroidLink>()

    init {
        // Every version says when a pairing begins, and when it ends with no bond, in a bond state
        // change. Android 16 also says when a bonded peer will not encrypt: earlier ones only drop
        // the link, and none says why in the link's own status. A Pixel 8 on Android 17 reports a
        // device that cleared its bonds as an encryption change that failed, and never as a
        // missing key.
        val receiver =
            object : BroadcastReceiver() {
                override fun onReceive(
                    context: Context,
                    intent: Intent,
                ) {
                    // The compat read: Android 13's typed `getParcelableExtra` can throw.
                    val device =
                        IntentCompat.getParcelableExtra(intent, BluetoothDevice.EXTRA_DEVICE, BluetoothDevice::class.java)
                            ?: return
                    when (intent.action) {
                        BluetoothDevice.ACTION_BOND_STATE_CHANGED -> {
                            val was = intent.getIntExtra(BluetoothDevice.EXTRA_PREVIOUS_BOND_STATE, BluetoothDevice.ERROR)
                            val now = intent.getIntExtra(BluetoothDevice.EXTRA_BOND_STATE, BluetoothDevice.ERROR)
                            // Android gives a reason only for a bond that fell to none.
                            val why =
                                if (now == BluetoothDevice.BOND_NONE) {
                                    ", reason ${intent.getIntExtra(EXTRA_UNBOND_REASON, BluetoothDevice.ERROR)}"
                                } else {
                                    ""
                                }
                            Log.i(TAG, "bond state $was to $now$why")
                            if (now == BluetoothDevice.BOND_BONDING && was != BluetoothDevice.BOND_BONDING) {
                                tell(device) { it.pairing() }
                            }
                            // Only a pairing that fell back to no bond is a failed one.
                            if (was == BluetoothDevice.BOND_BONDING && now == BluetoothDevice.BOND_NONE) {
                                tell(device) { it.pairingFailed() }
                            }
                        }

                        BluetoothDevice.ACTION_KEY_MISSING -> {
                            Log.i(TAG, "Android reports the bond's key missing at the peer")
                            tell(device) { it.keyMissing() }
                        }

                        BluetoothDevice.ACTION_ENCRYPTION_CHANGE -> {
                            val status = intent.getIntExtra(BluetoothDevice.EXTRA_ENCRYPTION_STATUS, 0)
                            val enabled = intent.getBooleanExtra(BluetoothDevice.EXTRA_ENCRYPTION_ENABLED, false)
                            Log.i(TAG, "encryption ${if (enabled) "on" else "off"}, status $status")
                            // Only a failure against a bond held here says the peer's is gone.
                            if (!enabled && status != 0 && device.bondState == BluetoothDevice.BOND_BONDED) {
                                tell(device) { it.keyMissing() }
                            }
                        }
                    }
                }
            }
        val filter =
            IntentFilter().apply {
                addAction(BluetoothDevice.ACTION_BOND_STATE_CHANGED)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA) {
                    addAction(BluetoothDevice.ACTION_KEY_MISSING)
                    addAction(BluetoothDevice.ACTION_ENCRYPTION_CHANGE)
                }
            }
        // Exported, since the Bluetooth stack sends these from a process of its own, which
        // Android does not count as the system. Each is an action only the stack may send.
        context.registerReceiver(receiver, filter, Context.RECEIVER_EXPORTED)
    }

    /** Pass Android's word about [device] to each link made here to it. */
    private fun tell(
        device: BluetoothDevice,
        event: (LinkEvents) -> Unit,
    ) = links.filter { it.address == device.address }.forEach { event(it.events) }

    override fun unusable(): RadioError? {
        val adapter = adapter ?: return RadioError(RadioErrorKind.NO_ADAPTER, "this phone has no Bluetooth")
        if (BLUETOOTH_PERMISSIONS.any { context.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }) {
            return RadioError(
                RadioErrorKind.UNAUTHORIZED,
                "Android does not let wartui use Bluetooth: allow Nearby devices for it in Settings",
            )
        }
        if (!adapter.isEnabled) return RadioError(RadioErrorKind.POWERED_OFF, "Bluetooth is off on this phone")
        return null
    }

    /**
     * The device at [peer], built with the random address type. Every peer the app connects to is
     * a link address, and every link address is static random. A device built without its address
     * type connects to a public address, which nothing answers, once Android holds no record of
     * the device. The check comes first because the call throws on a malformed address.
     */
    private fun device(peer: String): BluetoothDevice? =
        if (BluetoothAdapter.checkBluetoothAddress(peer)) {
            adapter?.getRemoteLeDevice(peer, BluetoothDevice.ADDRESS_TYPE_RANDOM)
        } else {
            null
        }

    // Only a bond: a typed device would connect without one, but a peer this phone holds no bond
    // for is scanned for, so a run that may not pair reaches a bonded device that advertises
    // rather than end on a remembered one the operator removed.
    override fun knows(peer: String): Boolean = bonded(peer)

    override fun listed(): List<Listed> {
        val bonded = adapter?.bondedDevices.orEmpty()
        val connected = manager?.getConnectedDevices(BluetoothProfile.GATT).orEmpty()
        return (bonded + connected).distinctBy { it.address }.map { Listed(it.address, it.name) }
    }

    override fun bonded(peer: String): Boolean = device(peer)?.bondState == BluetoothDevice.BOND_BONDED

    override fun linked(peer: String): Boolean {
        val device = device(peer) ?: return false
        return manager?.getConnectionState(device, BluetoothProfile.GATT) == BluetoothProfile.STATE_CONNECTED
    }

    /**
     * Why a scan would hear nothing, or null when it can. Without precise location, or with
     * location services off, Android starts a scan, gives it no results and says nothing. Only a
     * scan needs either: a connect to a bonded device needs no location, so [unusable] reads
     * neither.
     */
    private fun deaf(): RadioError? =
        when {
            context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED -> {
                RadioError(RadioErrorKind.LOCATION_REFUSED, "Android gives a scan no results without precise location")
            }

            !context.locationServicesOn() -> {
                RadioError(RadioErrorKind.LOCATION_OFF, "Android gives a scan no results with location services off")
            }

            else -> {
                null
            }
        }

    override fun startScan(
        heard: (Advert) -> Unit,
        failed: (Int) -> Unit,
    ): RadioError? {
        deaf()?.let { return it }
        val scanner =
            adapter?.bluetoothLeScanner
                ?: return RadioError(RadioErrorKind.POWERED_OFF, "Bluetooth is off on this phone")
        val callback =
            object : ScanCallback() {
                override fun onScanResult(
                    callbackType: Int,
                    result: ScanResult,
                ) = heard(advert(result))

                override fun onBatchScanResults(results: List<ScanResult>) = results.forEach { heard(advert(it)) }

                // Android reports a scan that did not start only here, after its call returned.
                override fun onScanFailed(errorCode: Int) {
                    Log.w(TAG, "the scan failed with Android's scan error $errorCode")
                    // A scan stopped or replaced since is not the one the driver holds.
                    if (scan === this) failed(errorCode)
                }
            }
        val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build()
        // Noted first: the failure can arrive on Android's thread before the call returns.
        scan = callback
        scanner.startScan(null, settings, callback)
        return null
    }

    private fun advert(result: ScanResult): Advert {
        val record = result.scanRecord
        val data = HashMap<Int, ByteArray>()
        record?.serviceData?.forEach { (uuid, bytes) -> shortUuid(uuid.uuid)?.let { data[it] = bytes } }
        return Advert(result.device.address, record?.deviceName, data)
    }

    override fun stopScan() {
        val callback = scan ?: return
        scan = null
        try {
            adapter?.bluetoothLeScanner?.stopScan(callback)
        } catch (e: IllegalStateException) {
            // Bluetooth went off under the scan, which ended it.
            Log.w(TAG, "the scan was already stopped", e)
        }
    }

    override fun connect(
        peer: String,
        uuids: LinkUuids,
        events: LinkEvents,
    ): Link? {
        val device = device(peer) ?: return null
        val link = AndroidLink(peer, uuids, events)
        // Not `autoConnect`: the link driver times the try and makes the next one itself. The
        // call's replacement is API 37's, newer than Android 13, the oldest this runs on.
        @Suppress("DEPRECATION")
        link.gatt = device.connectGatt(context, false, link, BluetoothDevice.TRANSPORT_LE) ?: return null
        links.add(link)
        return link
    }

    private inner class AndroidLink(
        val address: String,
        uuids: LinkUuids,
        val events: LinkEvents,
    ) : BluetoothGattCallback(),
        Link {
        lateinit var gatt: BluetoothGatt
        private val service = UUID.fromString(uuids.service)
        private val up = UUID.fromString(uuids.up)
        private val down = UUID.fromString(uuids.down)

        private fun characteristic(uuid: UUID): BluetoothGattCharacteristic? = gatt.getService(service)?.getCharacteristic(uuid)

        override fun requestMtu(size: Int): Boolean = gatt.requestMtu(size)

        override fun discover(): Boolean = gatt.discoverServices()

        override fun finds(): Boolean = characteristic(up) != null && characteristic(down) != null

        override fun subscribe(enable: Boolean): Boolean {
            val characteristic = characteristic(up) ?: return false
            val descriptor = characteristic.getDescriptor(CCCD) ?: return false
            if (!gatt.setCharacteristicNotification(characteristic, enable)) return false
            val value =
                if (enable) {
                    BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                } else {
                    BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE
                }
            return gatt.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
        }

        override fun write(
            bytes: ByteArray,
            withResponse: Boolean,
        ): Boolean {
            val characteristic = characteristic(down) ?: return false
            val type =
                if (withResponse) {
                    BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
                } else {
                    BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
                }
            return gatt.writeCharacteristic(characteristic, bytes, type) == BluetoothStatusCodes.SUCCESS
        }

        override fun disconnect() = gatt.disconnect()

        override fun close() {
            links.remove(this)
            gatt.close()
        }

        override fun onConnectionStateChange(
            gatt: BluetoothGatt,
            status: Int,
            newState: Int,
        ) {
            Log.i(TAG, "connection state $newState, GATT status $status")
            if (newState == BluetoothProfile.STATE_CONNECTED && status == BluetoothGatt.GATT_SUCCESS) {
                events.connected()
            } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                events.disconnected(status)
            }
        }

        override fun onMtuChanged(
            gatt: BluetoothGatt,
            mtu: Int,
            status: Int,
        ) {
            Log.i(TAG, "MTU $mtu, GATT status $status")
            events.mtu(mtu, status)
        }

        override fun onServicesDiscovered(
            gatt: BluetoothGatt,
            status: Int,
        ) {
            Log.i(TAG, "services discovered, GATT status $status")
            events.discovered(status)
        }

        override fun onDescriptorWrite(
            gatt: BluetoothGatt,
            descriptor: BluetoothGattDescriptor,
            status: Int,
        ) {
            Log.i(TAG, "descriptor written, GATT status $status")
            if (descriptor.uuid == CCCD) events.subscribed(status)
        }

        override fun onCharacteristicWrite(
            gatt: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            status: Int,
        ) {
            // Every frame the host sends passes here, so only a failure is worth a line.
            if (status != BluetoothGatt.GATT_SUCCESS) Log.i(TAG, "write failed, GATT status $status")
            events.written(status)
        }

        override fun onCharacteristicChanged(
            gatt: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            value: ByteArray,
        ) {
            if (characteristic.uuid == up) events.notified(value)
        }
    }
}
