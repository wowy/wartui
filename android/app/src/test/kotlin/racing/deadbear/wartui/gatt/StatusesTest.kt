package racing.deadbear.wartui.gatt

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.core.RadioErrorKind
import java.util.UUID

class StatusesTest {
    @Test
    fun `gatt status reads as not bonded when peer answers authentication or encryption`() {
        assertEquals(RadioErrorKind.NOT_BONDED, Statuses.request("the write", 5, keyMissing = false).kind)
        assertEquals(RadioErrorKind.NOT_BONDED, Statuses.request("the write", 15, keyMissing = false).kind)
    }

    @Test
    fun `gatt status reads as other when request fails for another reason`() {
        val error = Statuses.request("the write", 133, keyMissing = false)

        assertEquals(RadioErrorKind.OTHER, error.kind)
        // The number is in the words, since the bench reads it from the log.
        assertTrue("133" in error.text, error.text)
    }

    @Test
    fun `gatt status reads as disconnected when link ends`() {
        // 8 ends a link as a timeout, where it answers a request as an authorization failure.
        assertEquals(RadioErrorKind.DISCONNECTED, Statuses.end(8, keyMissing = false).kind)
        assertEquals(RadioErrorKind.DISCONNECTED, Statuses.end(999, keyMissing = false).kind)
    }

    @Test
    fun `gatt status reads as peer forgot bond when android reported key missing`() {
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.end(22, keyMissing = true).kind)
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.request("the write", 5, keyMissing = true).kind)
        // A command prints only the text, so the text says what to do and no status number.
        assertEquals(Statuses.FORGOTTEN, Statuses.end(257, keyMissing = true).text)
    }

    @Test
    fun `statuses name the wait when android refuses a scan as too frequent`() {
        val error = Statuses.scan(6)

        assertEquals(RadioErrorKind.OTHER, error.kind)
        assertTrue("five scans in 30 seconds" in error.text, error.text)
        assertTrue(error.text.endsWith("(scan error 6)"), error.text)
    }

    @Test
    fun `statuses give the number when android refuses a scan with an unknown error`() {
        assertEquals("Android refused the scan: scan error 9", Statuses.scan(9).text)
    }

    @Test
    fun `statuses never name the bridge when any status is worded`() {
        // The operator reads these, and calls the board a device. The range holds every number
        // the tables word, and numbers outside them, which take the fallback words.
        val texts =
            (0..300).flatMap { status ->
                listOf(
                    Statuses.request("the write", status, keyMissing = false).text,
                    Statuses.request("the write", status, keyMissing = true).text,
                    Statuses.end(status, keyMissing = false).text,
                    Statuses.end(status, keyMissing = true).text,
                    Statuses.scan(status).text,
                )
            }

        texts.forEach { assertFalse(it.contains("bridge", ignoreCase = true), it) }
    }

    @Test
    fun `short uuid is read when uuid is on the bluetooth base`() {
        assertEquals(0xFE10, shortUuid(UUID.fromString("0000fe10-0000-1000-8000-00805f9b34fb")))
    }

    @Test
    fun `short uuid is absent when uuid is not on the bluetooth base`() {
        assertNull(shortUuid(UUID.fromString("f2410001-0000-4000-8000-000000000001")))
        // A 32-bit UUID on the base is not a 16-bit one.
        assertNull(shortUuid(UUID.fromString("0001fe10-0000-1000-8000-00805f9b34fb")))
    }
}
