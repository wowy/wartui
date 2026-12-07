package racing.deadbear.wartui.socket

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbManager
import android.os.Build
import android.os.ParcelFileDescriptor
import java.io.FileDescriptor

/**
 * Android's USB host API under [UsbGate]: the attached devices, the permission dialog and the
 * open device's descriptor.
 */
class AndroidUsb(
    private val context: Context,
) {
    private val manager = context.getSystemService(UsbManager::class.java)
    val gate = UsbGate(Stack())

    private val receiver =
        object : BroadcastReceiver() {
            override fun onReceive(
                context: Context,
                intent: Intent,
            ) {
                val device = device(intent) ?: return
                when (intent.action) {
                    ACTION_PERMISSION -> {
                        gate.answered(device.deviceName, intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false))
                    }

                    UsbManager.ACTION_USB_DEVICE_DETACHED -> {
                        gate.detached(device.deviceName)
                    }

                    // Ask as the bridge is plugged in, so the first command finds the answer given.
                    UsbManager.ACTION_USB_DEVICE_ATTACHED -> {
                        gate.prepare(CH343_VID, CH343_PID)
                    }
                }
            }
        }

    /** Hear the dialog's answers and the plugs, and ask for a bridge already attached. */
    fun start() {
        val filter =
            IntentFilter().apply {
                addAction(ACTION_PERMISSION)
                addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
                addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
            }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
        } else {
            context.registerReceiver(receiver, filter)
        }
        gate.prepare(CH343_VID, CH343_PID)
    }

    private fun device(intent: Intent): UsbDevice? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(UsbManager.EXTRA_DEVICE)
        }

    private inner class Stack : UsbStack {
        private fun find(port: UsbPort): UsbDevice? = manager?.deviceList?.get(port.name)

        override fun attached(): List<UsbPort> =
            manager
                ?.deviceList
                ?.values
                .orEmpty()
                .map { UsbPort(it.deviceName, it.vendorId, it.productId) }

        override fun hasPermission(port: UsbPort): Boolean = find(port)?.let { manager?.hasPermission(it) } ?: false

        override fun requestPermission(port: UsbPort) {
            val device = find(port) ?: return
            // Named for this app alone, as Android requires of an intent it may fill in.
            val answer = Intent(ACTION_PERMISSION).setPackage(context.packageName)
            manager?.requestPermission(
                device,
                PendingIntent.getBroadcast(context, 0, answer, PendingIntent.FLAG_MUTABLE),
            )
        }

        override fun open(port: UsbPort): OpenUsb? {
            val device = find(port) ?: return null
            val connection = manager?.openDevice(device) ?: return null
            // A duplicate, as an object the socket can send. It names the same open file, so
            // the binary's claims are made on the file this app holds.
            val duplicate = ParcelFileDescriptor.fromFd(connection.fileDescriptor)
            return object : OpenUsb {
                override val descriptor: FileDescriptor = duplicate.fileDescriptor

                override fun close() {
                    duplicate.close()
                    connection.close()
                }
            }
        }
    }

    companion object {
        /** The bridge board's CH343, as `wartui_bridge::ports` names it. */
        const val CH343_VID = 0x1A86
        const val CH343_PID = 0x55D3

        private const val ACTION_PERMISSION = "racing.deadbear.wartui.terminal.USB_PERMISSION"
    }
}
