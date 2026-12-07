package racing.deadbear.wartui.socket

import android.net.LocalSocket
import android.net.LocalSocketAddress
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import java.io.File
import java.io.FileDescriptor
import java.io.FileInputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

private const val VID = AndroidUsb.CH343_VID
private const val PID = AndroidUsb.CH343_PID
private const val DEADLINE_S = 30L

/**
 * The app's socket on a device, where Android's own socket classes send the descriptor. A file
 * stands in for the USB device, which an emulator has none of.
 */
class AppSocketTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    /** A phone with one bridge attached and allowed, whose device is [standIn]. */
    private class OneBridge(
        private val standIn: File,
    ) : UsbStack {
        val closed = CountDownLatch(1)

        override fun attached() = listOf(UsbPort("/dev/bus/usb/001/002", VID, PID))

        override fun hasPermission(port: UsbPort) = true

        override fun requestPermission(port: UsbPort) {}

        override fun open(port: UsbPort): OpenUsb {
            val stream = FileInputStream(standIn)
            return object : OpenUsb {
                override val descriptor: FileDescriptor = stream.fd

                override fun close() {
                    stream.close()
                    closed.countDown()
                }
            }
        }
    }

    /** A phone with nothing attached. */
    private class NoBridge : UsbStack {
        override fun attached() = emptyList<UsbPort>()

        override fun hasPermission(port: UsbPort) = false

        override fun requestPermission(port: UsbPort) {}

        override fun open(port: UsbPort): OpenUsb? = null
    }

    /** A socket served over [stack], and a connection to it as the binary makes one. */
    private fun connect(
        name: String,
        stack: UsbStack,
    ): LocalSocket = connect(name, UsbGate(stack))

    private fun connect(
        name: String,
        gate: UsbGate,
    ): LocalSocket {
        val path = File(context.cacheDir, name).path
        AppSocket(path, gate) { _, _ -> error("these connections ask for no radio") }.start()
        return LocalSocket().apply { connect(LocalSocketAddress(path, LocalSocketAddress.Namespace.FILESYSTEM)) }
    }

    @Test
    fun usb_server_passes_descriptor_when_stack_opens_a_device() {
        val standIn = File(context.cacheDir, "usb-stand-in").apply { writeText("the bridge") }
        val stack = OneBridge(standIn)
        val binary = connect("granted.sock", stack)

        binary.outputStream.write(Records.encode(Record.UsbOpen(VID, PID)))

        assertEquals(Record.UsbGranted, Records.read(binary.inputStream))
        val descriptors = binary.ancillaryFileDescriptors
        assertEquals(1, descriptors?.size, "one descriptor rides the grant")
        // The descriptor received names the file the stack opened.
        assertEquals("the bridge", FileInputStream(descriptors!![0]).use { it.readBytes().decodeToString() })

        // The connection is the binary's hold on the device: its end lets the device go.
        assertEquals(1L, stack.closed.count)
        binary.close()
        assertTrue(stack.closed.await(DEADLINE_S, TimeUnit.SECONDS), "the device stayed open")
    }

    @Test
    fun usb_server_ends_granted_connection_when_device_is_unplugged() {
        val standIn = File(context.cacheDir, "usb-unplugged").apply { writeText("the bridge") }
        val stack = OneBridge(standIn)
        val gate = UsbGate(stack)
        val binary = connect("unplugged.sock", gate)
        binary.outputStream.write(Records.encode(Record.UsbOpen(VID, PID)))
        assertEquals(Record.UsbGranted, Records.read(binary.inputStream))

        gate.detached(stack.attached().single().name)

        // The end of the connection is how the binary learns its descriptor is dead.
        binary.soTimeout = TimeUnit.SECONDS.toMillis(DEADLINE_S).toInt()
        assertNull(Records.read(binary.inputStream))
        assertTrue(stack.closed.await(DEADLINE_S, TimeUnit.SECONDS), "the device stayed open")
        binary.close()
    }

    @Test
    fun usb_server_refuses_with_a_reason_when_no_device_is_attached() {
        val binary = connect("refused.sock", NoBridge())

        binary.outputStream.write(Records.encode(Record.UsbOpen(VID, PID)))

        val answer = Records.read(binary.inputStream) as Record.UsbRefused
        assertEquals(Refusal.NoDevice, answer.why)
        assertNull(binary.ancillaryFileDescriptors)
        // A refusal is the whole exchange.
        assertNull(Records.read(binary.inputStream))
        binary.close()
    }
}
