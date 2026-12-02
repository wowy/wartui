package racing.deadbear.wartui.socket

import java.io.FileDescriptor
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

private const val VID = 0x1A86
private const val PID = 0x55D3

/** A phone's USB, scripted. */
private class FakeStack : UsbStack {
    val ports = ArrayList<UsbPort>()
    val permitted = HashSet<String>()
    val asked = ArrayList<String>()
    val opened = ArrayList<FakeOpen>()
    var opens = true

    override fun attached(): List<UsbPort> = ports

    override fun hasPermission(port: UsbPort) = port.name in permitted

    override fun requestPermission(port: UsbPort) {
        asked.add(port.name)
    }

    override fun open(port: UsbPort): OpenUsb? = if (opens) FakeOpen().also(opened::add) else null
}

private class FakeOpen : OpenUsb {
    var closed = false
    override val descriptor = FileDescriptor()

    override fun close() {
        closed = true
    }
}

class UsbGateTest {
    private val stack = FakeStack()
    private val gate = UsbGate(stack)
    private val bridge = UsbPort("/dev/bus/usb/001/002", VID, PID)

    private fun refusal(answer: UsbAnswer): Refusal = (answer as UsbAnswer.Refused).why

    @Test
    fun usb_gate_refuses_as_no_device_when_no_ch343_is_attached() {
        stack.ports.add(UsbPort("/dev/bus/usb/001/003", 0x0781, 0x5581))

        assertEquals(Refusal.NoDevice, refusal(gate.request(VID, PID)))
        assertTrue(stack.asked.isEmpty())
    }

    @Test
    fun usb_gate_refuses_as_several_when_two_ch343s_are_attached() {
        stack.ports.add(bridge)
        stack.ports.add(UsbPort("/dev/bus/usb/001/004", VID, PID))

        assertEquals(Refusal.Several, refusal(gate.request(VID, PID)))
    }

    @Test
    fun usb_gate_asks_permission_once_when_requests_repeat() {
        stack.ports.add(bridge)

        // wartui's transport sweeps while the dialog is up, and each sweep asks again.
        repeat(3) { assertEquals(Refusal.PermissionPending, refusal(gate.request(VID, PID))) }

        assertEquals(listOf(bridge.name), stack.asked)
    }

    @Test
    fun usb_gate_grants_device_when_permission_is_held() {
        stack.ports.add(bridge)
        stack.permitted.add(bridge.name)

        val answer = gate.request(VID, PID) as UsbAnswer.Granted

        assertSame(stack.opened.single().descriptor, answer.device.descriptor)
        assertFalse(stack.opened.single().closed)
    }

    @Test
    fun usb_gate_closes_the_stacks_device_when_granted_device_is_closed() {
        stack.ports.add(bridge)
        stack.permitted.add(bridge.name)
        val answer = gate.request(VID, PID) as UsbAnswer.Granted

        answer.device.close()

        assertTrue(stack.opened.single().closed)
    }

    @Test
    fun usb_gate_tells_of_the_unplug_when_granted_device_is_detached() {
        stack.ports.add(bridge)
        stack.permitted.add(bridge.name)
        var unplugged = 0
        gate.request(VID, PID) { unplugged++ }

        gate.detached(bridge.name)
        // Android says it once. A second word is of a device plugged in since.
        gate.detached(bridge.name)

        assertEquals(1, unplugged)
    }

    @Test
    fun usb_gate_tells_nothing_of_the_unplug_when_device_was_closed_first() {
        stack.ports.add(bridge)
        stack.permitted.add(bridge.name)
        var unplugged = 0
        val answer = gate.request(VID, PID) { unplugged++ } as UsbAnswer.Granted

        // wartui exited, and its connection's end closed the device.
        answer.device.close()
        gate.detached(bridge.name)

        assertEquals(0, unplugged)
    }

    @Test
    fun usb_gate_tells_only_the_unplugged_devices_holder_when_another_is_detached() {
        stack.ports.add(bridge)
        stack.permitted.add(bridge.name)
        var unplugged = 0
        gate.request(VID, PID) { unplugged++ }

        gate.detached("/dev/bus/usb/001/009")

        assertEquals(0, unplugged)
    }

    @Test
    fun usb_gate_grants_device_when_operator_allows_the_dialog() {
        stack.ports.add(bridge)
        assertEquals(Refusal.PermissionPending, refusal(gate.request(VID, PID)))

        stack.permitted.add(bridge.name)
        gate.answered(bridge.name, granted = true)

        assertTrue(gate.request(VID, PID) is UsbAnswer.Granted)
    }

    @Test
    fun usb_gate_refuses_as_denied_when_operator_refuses_the_dialog() {
        stack.ports.add(bridge)
        gate.request(VID, PID)

        gate.answered(bridge.name, granted = false)

        // No second dialog: the operator has answered for this plug.
        assertEquals(Refusal.PermissionDenied, refusal(gate.request(VID, PID)))
        assertEquals(1, stack.asked.size)
    }

    @Test
    fun usb_gate_asks_again_when_refused_device_is_plugged_back_in() {
        stack.ports.add(bridge)
        gate.request(VID, PID)
        gate.answered(bridge.name, granted = false)

        gate.detached(bridge.name)

        assertEquals(Refusal.PermissionPending, refusal(gate.request(VID, PID)))
        assertEquals(2, stack.asked.size)
    }

    @Test
    fun usb_gate_refuses_as_open_failed_when_android_opens_nothing() {
        stack.ports.add(bridge)
        stack.permitted.add(bridge.name)
        stack.opens = false

        assertEquals(Refusal.OpenFailed, refusal(gate.request(VID, PID)))
    }

    @Test
    fun usb_gate_asks_ahead_when_bridge_is_attached_without_permission() {
        stack.ports.add(bridge)

        gate.prepare(VID, PID)
        // The request that follows finds the dialog already up.
        gate.request(VID, PID)

        assertEquals(listOf(bridge.name), stack.asked)
    }

    @Test
    fun usb_gate_asks_nothing_ahead_when_permission_is_held() {
        stack.ports.add(bridge)
        stack.permitted.add(bridge.name)

        gate.prepare(VID, PID)

        assertTrue(stack.asked.isEmpty())
    }

    @Test
    fun usb_gate_keeps_the_dialog_back_when_held() {
        stack.ports.add(bridge)
        gate.hold()

        // The request is pending all the same: the dialog is coming.
        gate.prepare(VID, PID)
        assertEquals(Refusal.PermissionPending, refusal(gate.request(VID, PID)))

        assertTrue(stack.asked.isEmpty())
    }

    @Test
    fun usb_gate_asks_once_when_released_after_requests_under_a_hold() {
        stack.ports.add(bridge)
        gate.hold()
        gate.prepare(VID, PID)
        repeat(2) { gate.request(VID, PID) }

        gate.release()
        gate.request(VID, PID)

        assertEquals(listOf(bridge.name), stack.asked)
    }

    @Test
    fun usb_gate_asks_nothing_at_release_when_held_device_was_unplugged() {
        stack.ports.add(bridge)
        gate.hold()
        gate.prepare(VID, PID)
        stack.ports.clear()
        gate.detached(bridge.name)

        gate.release()

        assertTrue(stack.asked.isEmpty())
    }

    @Test
    fun usb_gate_asks_at_once_when_released_with_nothing_waiting() {
        gate.hold()
        gate.release()
        stack.ports.add(bridge)

        gate.prepare(VID, PID)

        assertEquals(listOf(bridge.name), stack.asked)
    }
}
