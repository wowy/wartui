package racing.deadbear.wartui.platform.usb

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.os.ParcelFileDescriptor
import androidx.core.content.IntentCompat
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import racing.deadbear.wartui.appcore.AppLog
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap

/**
 * [UsbHost] on Android's [UsbManager]. It decides nothing: the rules are [PlatformUsbGate]'s.
 *
 * It reads the devices and their grants again at each plug, unplug and answer, and whenever the
 * activity resumes. Accepting Android's offer to open the app grants the device with no broadcast,
 * and the activity's resume is what follows it.
 *
 * It claims no interface: the claim is Rust's. A log line names a device by its id alone, never by
 * its serial number.
 */
class AndroidUsbHost(
    private val context: Context,
    private val log: AppLog,
) : UsbHost {
    private val manager: UsbManager? = context.getSystemService(UsbManager::class.java)

    private val devices = MutableStateFlow(emptyList<UsbBridge>())
    override val attached: StateFlow<List<UsbBridge>> = devices.asStateFlow()

    /** Who waits for the dialog's answer, by device id. */
    private val asking = ConcurrentHashMap<Int, CompletableDeferred<Boolean>>()

    /** Each opened device's connection, by device id, until it is released. */
    private val connections = ConcurrentHashMap<Int, UsbDeviceConnection>()

    private val receiver =
        object : BroadcastReceiver() {
            override fun onReceive(
                context: Context,
                intent: Intent,
            ) {
                // Before the answer is passed on, so whoever waited for it reads the grant.
                refresh()
                if (intent.action != ACTION_PERMISSION) return
                val device = IntentCompat.getParcelableExtra(intent, UsbManager.EXTRA_DEVICE, UsbDevice::class.java) ?: return
                val granted = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
                log.info("USB permission for device ${device.deviceId}: granted=$granted")
                asking[device.deviceId]?.complete(granted)
            }
        }

    init {
        val filter =
            IntentFilter().apply {
                addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
                addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
                addAction(ACTION_PERMISSION)
            }
        context.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
        refresh()
    }

    /** Read the devices and their grants again. On the main thread alone, so no reading overwrites a later one. */
    fun refresh() {
        val now = found().map { UsbBridge(it.deviceId, manager?.hasPermission(it) == true) }
        if (now != devices.value) log.info("on the USB port: ${now.ifEmpty { "nothing" }}")
        devices.value = now
    }

    override suspend fun requestPermission(bridge: UsbBridge): Boolean {
        val device = find(bridge) ?: return false
        val answer = CompletableDeferred<Boolean>()
        asking[bridge.id] = answer
        try {
            // Android fills the answer into this intent, so it is mutable, and so it must name
            // this app alone.
            val intent = Intent(ACTION_PERMISSION).setPackage(context.packageName)
            manager?.requestPermission(device, PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_MUTABLE))
            return answer.await()
        } finally {
            asking.remove(bridge.id, answer)
        }
    }

    /**
     * The descriptor is a duplicate, detached from its owner, so Rust closes its own and the
     * connection closes the other.
     */
    override fun open(bridge: UsbBridge): Int? {
        val connection = connect(bridge) ?: return null
        return try {
            val fd = ParcelFileDescriptor.fromFd(connection.fileDescriptor).detachFd()
            connections.put(bridge.id, connection)?.close()
            fd
        } catch (failed: IOException) {
            log.warn("USB device ${bridge.id} gave no descriptor: $failed")
            connection.close()
            null
        }
    }

    private fun connect(bridge: UsbBridge): UsbDeviceConnection? {
        val connection =
            try {
                find(bridge)?.let { manager?.openDevice(it) }
            } catch (refused: SecurityException) {
                log.warn("USB device ${bridge.id} refused: $refused")
                null
            }
        if (connection == null) log.warn("USB device ${bridge.id} did not open")
        return connection
    }

    override fun close(fd: Int) {
        try {
            ParcelFileDescriptor.adoptFd(fd).close()
        } catch (failed: IOException) {
            log.warn("a USB descriptor did not close: $failed")
        }
    }

    override fun release(bridge: UsbBridge) {
        connections.remove(bridge.id)?.close()
        log.info("USB device ${bridge.id} released")
    }

    private fun find(bridge: UsbBridge): UsbDevice? = found().firstOrNull { it.deviceId == bridge.id }

    private fun found(): List<UsbDevice> =
        manager
            ?.deviceList
            ?.values
            .orEmpty()
            .filter { it.vendorId == VENDOR_ID && it.productId == PRODUCT_ID }

    private companion object {
        /**
         * The CH343 behind the device's DATA port, as `wartui_bridge::ports` names it.
         * `res/xml/usb_device_filter.xml` names it too, in decimal.
         */
        const val VENDOR_ID = 0x1A86
        const val PRODUCT_ID = 0x55D3

        const val ACTION_PERMISSION = "racing.deadbear.wartui.action.USB_PERMISSION"
    }
}
