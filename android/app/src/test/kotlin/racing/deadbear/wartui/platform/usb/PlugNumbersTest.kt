package racing.deadbear.wartui.platform.usb

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test

class PlugNumbersTest {
    private val numbers = PlugNumbers()

    /** The plug of [DEVICE] once a reading lists it. */
    private fun plug(): Int = numbers.read(listOf(DEVICE)).getValue(DEVICE)

    @Test
    fun `plug numbers keep a plug when device stays listed`() {
        val first = plug()

        assertEquals(first, plug())
        assertEquals(first, numbers.read(listOf(OTHER, DEVICE))[DEVICE])
        assertEquals(DEVICE, numbers.deviceId(first))
    }

    @Test
    fun `plug numbers give a new plug when a reading missed the device`() {
        val first = plug()

        assertEquals(emptyMap<Int, Int>(), numbers.read(emptyList()))
        assertNull(numbers.deviceId(first))

        assertNotEquals(first, plug())
        assertNull(numbers.deviceId(first))
    }

    @Test
    fun `plug numbers give a new plug when device is listed again after its unplug was reported`() {
        val first = plug()

        numbers.unplugged(DEVICE)
        assertNull(numbers.deviceId(first))

        assertNotEquals(first, plug())
    }

    @Test
    fun `plug numbers differ when two devices are listed`() {
        val plugs = numbers.read(listOf(DEVICE, OTHER))

        assertNotEquals(plugs[DEVICE], plugs[OTHER])
        assertEquals(setOf(DEVICE, OTHER), plugs.keys)
    }

    @Test
    fun `plug numbers keep the other device's plug when one is unplugged`() {
        val plugs = numbers.read(listOf(DEVICE, OTHER))

        numbers.unplugged(DEVICE)

        assertEquals(plugs[OTHER], numbers.read(listOf(DEVICE, OTHER))[OTHER])
    }

    @Test
    fun `plug numbers never repeat when devices come and go`() {
        val given =
            List(4) {
                val plugs = numbers.read(listOf(DEVICE, OTHER)).values
                if (it % 2 == 0) numbers.read(emptyList()) else listOf(DEVICE, OTHER).forEach(numbers::unplugged)
                plugs
            }.flatten()

        assertEquals(given.size, given.toSet().size)
    }

    private companion object {
        /** Android's ids, as it makes them from a device's path on the bus. */
        const val DEVICE = 1002
        const val OTHER = 1003
    }
}
