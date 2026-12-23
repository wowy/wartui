package racing.deadbear.wartui.source

import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test

class AdvertisingDataTest {
    @Test
    fun `advertised name is the complete one when both are sent`() {
        val data = mapOf(0x08 to "kit".toByteArray(), 0x09 to "kitchen".toByteArray())

        assertArrayEquals("kitchen".toByteArray(), advertisedName(data))
    }

    @Test
    fun `advertised name is the shortened one when no complete one is sent`() {
        assertArrayEquals("kit".toByteArray(), advertisedName(mapOf(0x08 to "kit".toByteArray())))
        assertArrayEquals("kit".toByteArray(), advertisedName(mapOf(0x08 to "kit".toByteArray(), 0x09 to ByteArray(0))))
    }

    @Test
    fun `advertised name keeps its bytes when they are not utf 8`() {
        val bytes = byteArrayOf(0x6B, 0xFF.toByte(), 0xC3.toByte())

        assertArrayEquals(bytes, advertisedName(mapOf(0x09 to bytes)))
    }

    @Test
    fun `advertised name is empty when none is sent`() {
        assertEquals(0, advertisedName(mapOf(0x01 to byteArrayOf(6))).size)
    }

    @Test
    fun `advertised company is read little endian when manufacturer data is sent`() {
        val data = byteArrayOf(0x4C, 0x00, 0x02, 0x15)

        assertEquals(0x004C.toUShort(), advertisedCompany(mapOf(0xFF to data)))
        assertEquals(0xFEDC.toUShort(), advertisedCompany(mapOf(0xFF to byteArrayOf(0xDC.toByte(), 0xFE.toByte()))))
    }

    @Test
    fun `advertised company is none when manufacturer data is absent or cut short`() {
        assertNull(advertisedCompany(emptyMap()))
        assertNull(advertisedCompany(mapOf(0xFF to byteArrayOf(0x4C))))
    }

    @Test
    fun `platform advert hides address and name when printed`() {
        // A locally administered address.
        val advert = PlatformAdvert("02:00:5E:10:44:C0", "kitchen".toByteArray(), 0x004C.toUShort(), -70, 1)

        for (printed in listOf("$advert", "${BluetoothScanEvent.Heard(advert)}")) {
            assertFalse(printed.contains("44:C0") || printed.contains("kitchen"), printed)
        }
    }
}
