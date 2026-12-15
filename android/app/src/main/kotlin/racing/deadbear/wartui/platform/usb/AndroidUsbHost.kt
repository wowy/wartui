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
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import racing.deadbear.wartui.appcore.AppLog
import java.io.IOException
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/**
 * [UsbHost] on Android's [UsbManager]. It decides nothing: the rules are [PlatformUsbGate]'s.
 *
 * It reads the devices and their grants again at each plug, unplug and answer, and whenever the
 * activity resumes. Accepting Android's offer to open the app grants the device with no broadcast,
 * and the activity's resume is what follows it.
 *
 * **A [UsbBridge.id] is a plug's number from [PlugNumbers], never Android's device id**, which a
 * replugged device may have again. Android's id stays in this class.
 *
 * It claims no interface: the claim is Rust's. A log line names a device by its plug and Android's
 * id, never by its serial number.
 */
class AndroidUsbHost(
    private val context: Context,
    private val log: AppLog,
) : UsbHost {
    private val manager: UsbManager? = context.getSystemService(UsbManager::class.java)

    private val numbers = PlugNumbers()

    private val devices = MutableStateFlow(emptyList<UsbBridge>())
    override val attached: StateFlow<List<UsbBridge>> = devices.asStateFlow()

    private val answers = PermissionAnswers(UUID.randomUUID().toString())

    /** Each opened device, by plug, until it is released. */
    private val opened = ConcurrentHashMap<Int, Opened>()

    private val receiver =
        object : BroadcastReceiver() {
            override fun onReceive(
                context: Context,
                intent: Intent,
            ) {
                val device = IntentCompat.getParcelableExtra(intent, UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
                // Before the reading, which may already list the device's next plug under the same id.
                if (intent.action == UsbManager.ACTION_USB_DEVICE_DETACHED) device?.let { numbers.unplugged(it.deviceId) }
                // Before the answer is passed on, so whoever waited for it reads the grant.
                refresh()
                if (intent.action != ACTION_PERMISSION) return
                val plug = intent.getIntExtra(EXTRA_PLUG, 0)
                val granted = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
                log.info("USB permission for ${named(plug, device?.deviceId)}: granted=$granted")
                answers.answer(intent.identifier, plug, granted)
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
        val found = found().associateBy { it.deviceId }
        val plugs = numbers.read(found.keys.toList())
        val now = plugs.map { (deviceId, plug) -> UsbBridge(plug, found[deviceId]?.let { manager?.hasPermission(it) } == true) }
        if (now != devices.value) {
            val listed = now.map { "${named(it.id, numbers.deviceId(it.id))} granted=${it.granted}" }
            log.info("on the USB port: ${listed.ifEmpty { "nothing" }}")
        }
        devices.value = now
    }

    /**
     * Each plug has an intent of its own, and the answer carries the plug back. Android may
     * answer an unplugged device's dialog late, after the replug, and the device id it names may
     * be the replugged device's too.
     *
     * The intent's identifier is this process's ([PermissionAnswers]). Android ignores the extras
     * when it matches an intent to an earlier ask, so a token among them could hand this process a
     * killed one's intent, token and all. The identifier takes part in the match.
     */
    override suspend fun requestPermission(bridge: UsbBridge): Boolean {
        val device = find(bridge) ?: return false
        return answers.await(bridge.id) {
            // Android fills the answer into this intent, so it is mutable, and so it must name
            // this app alone.
            val intent =
                Intent(ACTION_PERMISSION)
                    .setPackage(context.packageName)
                    .setIdentifier(answers.identifier)
                    .putExtra(EXTRA_PLUG, bridge.id)
            // The request code keeps the plugs' intents apart, since the extras do not.
            manager?.requestPermission(device, PendingIntent.getBroadcast(context, bridge.id, intent, PendingIntent.FLAG_MUTABLE))
        }
    }

    /**
     * The descriptor is a duplicate, detached from its owner, so Rust closes its own and the
     * connection closes the other.
     */
    override fun open(bridge: UsbBridge): Int? {
        val device = find(bridge)
        val name = named(bridge.id, device?.deviceId)
        val connection = device?.let { connect(it, name) }
        if (connection == null) {
            log.warn("USB $name did not open")
            return null
        }
        return try {
            val fd = ParcelFileDescriptor.fromFd(connection.fileDescriptor).detachFd()
            opened.put(bridge.id, Opened(name, connection))?.connection?.close()
            fd
        } catch (failed: IOException) {
            log.warn("USB $name gave no descriptor: $failed")
            connection.close()
            null
        }
    }

    private fun connect(
        device: UsbDevice,
        name: String,
    ): UsbDeviceConnection? =
        try {
            manager?.openDevice(device)
        } catch (refused: SecurityException) {
            log.warn("USB $name refused: $refused")
            null
        }

    override fun close(fd: Int) {
        try {
            ParcelFileDescriptor.adoptFd(fd).close()
        } catch (failed: IOException) {
            log.warn("a USB descriptor did not close: $failed")
        }
    }

    override fun release(bridge: UsbBridge) {
        val released = opened.remove(bridge.id)
        released?.connection?.close()
        log.info("USB ${released?.name ?: named(bridge.id, null)} released")
    }

    /** The device of [bridge]'s plug, or null once the plug has ended. */
    private fun find(bridge: UsbBridge): UsbDevice? = numbers.deviceId(bridge.id)?.let { id -> found().firstOrNull { it.deviceId == id } }

    private fun found(): List<UsbDevice> =
        manager
            ?.deviceList
            ?.values
            .orEmpty()
            .filter { it.vendorId == VENDOR_ID && it.productId == PRODUCT_ID }

    /** How a log line names a device. */
    private fun named(
        plug: Int,
        deviceId: Int?,
    ): String = "plug $plug (device ${deviceId ?: "gone"})"

    /** An opened device's [connection], and the [name] its log lines give it after the unplug. */
    private class Opened(
        val name: String,
        val connection: UsbDeviceConnection,
    )

    private companion object {
        /**
         * The CH343 behind the device's DATA port, as `wartui_bridge::ports` names it.
         * `res/xml/usb_device_filter.xml` names it too, in decimal.
         */
        const val VENDOR_ID = 0x1A86
        const val PRODUCT_ID = 0x55D3

        const val ACTION_PERMISSION = "racing.deadbear.wartui.action.USB_PERMISSION"

        /** The plug a permission answer is for, beside the extras Android adds. */
        const val EXTRA_PLUG = "racing.deadbear.wartui.extra.USB_PLUG"
    }
}
