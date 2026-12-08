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
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.TimeUnit

private const val TAG = "wartui-gatt"

/** The descriptor that turns a characteristic's notifications on at the peer. */
private val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

/**
 * Android's Bluetooth, as [GattDriver] asks for it. It decides nothing: each method is one call
 * into the platform, and each callback one event, logged with its status for the bench.
 *
 * Every call needs a permission the operator grants. [unusable] reads them, and the driver asks
 * it before each request.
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
        // Android 16 says when a bonded peer will not encrypt. Earlier ones only drop the link,
        // and none says why in the link's own status. A Pixel 8 on Android 17 reports a bridge
        // that cleared its bonds as an encryption change that failed, and never as a missing key.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA) {
            val receiver =
                object : BroadcastReceiver() {
                    override fun onReceive(
                        context: Context,
                        intent: Intent,
                    ) {
                        val device =
                            intent.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE, BluetoothDevice::class.java)
                                ?: return
                        when (intent.action) {
                            BluetoothDevice.ACTION_KEY_MISSING -> {
                                Log.i(TAG, "Android reports the bond's key missing at the peer")
                            }

                            BluetoothDevice.ACTION_ENCRYPTION_CHANGE -> {
                                val status = intent.getIntExtra(BluetoothDevice.EXTRA_ENCRYPTION_STATUS, 0)
                                val enabled = intent.getBooleanExtra(BluetoothDevice.EXTRA_ENCRYPTION_ENABLED, false)
                                Log.i(TAG, "encryption ${if (enabled) "on" else "off"}, status $status")
                                // Only a failure against a bond held here says the peer's is gone.
                                if (enabled || status == 0 || device.bondState != BluetoothDevice.BOND_BONDED) return
                            }

                            else -> {
                                return
                            }
                        }
                        links.filter { it.address == device.address }.forEach { it.events.keyMissing() }
                    }
                }
            val filter =
                IntentFilter().apply {
                    addAction(BluetoothDevice.ACTION_KEY_MISSING)
                    addAction(BluetoothDevice.ACTION_ENCRYPTION_CHANGE)
                }
            // Exported, since the Bluetooth stack sends these from a process of its own, which
            // Android does not count as the system. Both are actions only the stack may send.
            context.registerReceiver(receiver, filter, Context.RECEIVER_EXPORTED)
        }
    }

    override fun unusable(): RadioError? {
        val adapter = adapter ?: return RadioError(RadioErrorKind.NO_ADAPTER, "this phone has no Bluetooth")
        if (PERMISSIONS.any { context.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }) {
            return RadioError(
                RadioErrorKind.UNAUTHORIZED,
                "Android does not let wartui use Bluetooth: allow Nearby devices for it in Settings",
            )
        }
        if (!adapter.isEnabled) return RadioError(RadioErrorKind.POWERED_OFF, "Bluetooth is off on this phone")
        return null
    }

    private fun device(peer: String): BluetoothDevice? =
        if (BluetoothAdapter.checkBluetoothAddress(peer)) adapter?.getRemoteDevice(peer) else null

    override fun knows(peer: String): Boolean {
        val device = device(peer) ?: return false
        // A bond, or an address type Android has cached from hearing it: either connects unheard.
        return device.bondState == BluetoothDevice.BOND_BONDED || device.type != BluetoothDevice.DEVICE_TYPE_UNKNOWN
    }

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

    override fun startScan(
        heard: (Advert) -> Unit,
        failed: (Int) -> Unit,
    ): RadioError? {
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
        // call's replacement is newer than Android 12, the oldest this runs on.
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
            return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                gatt.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
            } else {
                @Suppress("DEPRECATION")
                descriptor.value = value
                @Suppress("DEPRECATION")
                gatt.writeDescriptor(descriptor)
            }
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
            return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                gatt.writeCharacteristic(characteristic, bytes, type) == BluetoothStatusCodes.SUCCESS
            } else {
                characteristic.writeType = type
                @Suppress("DEPRECATION")
                characteristic.value = bytes
                @Suppress("DEPRECATION")
                gatt.writeCharacteristic(characteristic)
            }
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

        // Android 13 and later hand the value over, and call only this one.
        override fun onCharacteristicChanged(
            gatt: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            value: ByteArray,
        ) {
            if (characteristic.uuid == up) events.notified(value)
        }

        // Android 12 keeps the value in the characteristic, which the next notification overwrites.
        @Deprecated("Android 13 and later call the three-argument form")
        override fun onCharacteristicChanged(
            gatt: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
        ) {
            @Suppress("DEPRECATION")
            val value = characteristic.value ?: return
            if (characteristic.uuid == up) events.notified(value.copyOf())
        }
    }

    companion object {
        /** What the operator grants as "Nearby devices". */
        val PERMISSIONS = arrayOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
    }
}

/** A [Serial] on one thread of its own, for the life of the app. A task that throws is logged. */
class ThreadSerial(
    name: String,
) : Serial {
    private val executor =
        Executors.newSingleThreadScheduledExecutor { task ->
            Thread(task, name).apply { isDaemon = true }
        }

    override fun run(task: () -> Unit) = submit { executor.execute(guarded(task)) }

    override fun later(
        ms: Long,
        task: () -> Unit,
    ) = submit {
        executor.schedule(guarded(task), ms, TimeUnit.MILLISECONDS)
    }

    private fun guarded(task: () -> Unit) =
        Runnable {
            try {
                task()
            } catch (e: RuntimeException) {
                Log.e(TAG, "a radio task failed", e)
            }
        }

    private fun submit(submit: () -> Unit) {
        try {
            submit()
        } catch (e: RejectedExecutionException) {
            Log.w(TAG, "a radio task came after the thread ended", e)
        }
    }
}
