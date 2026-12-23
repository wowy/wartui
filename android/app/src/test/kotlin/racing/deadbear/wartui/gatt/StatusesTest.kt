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
        assertEquals(RadioErrorKind.NOT_BONDED, Statuses.request("the write", 5, keyMissing = false, pairingFailed = false).kind)
        assertEquals(RadioErrorKind.NOT_BONDED, Statuses.request("the write", 15, keyMissing = false, pairingFailed = false).kind)
    }

    @Test
    fun `gatt status reads as other when request fails for another reason`() {
        val error = Statuses.request("the write", 133, keyMissing = false, pairingFailed = false)

        assertEquals(RadioErrorKind.OTHER, error.kind)
        // The number is in the words, since the bench reads it from the log.
        assertTrue("133" in error.text, error.text)
    }

    @Test
    fun `gatt status reads as disconnected when link ends`() {
        // 8 ends a link as a timeout, where it answers a request as an authorization failure.
        assertEquals(RadioErrorKind.DISCONNECTED, Statuses.end(8, keyMissing = false, pairingFailed = false).kind)
        assertEquals(RadioErrorKind.DISCONNECTED, Statuses.end(999, keyMissing = false, pairingFailed = false).kind)
    }

    @Test
    fun `gatt status reads as peer forgot bond when android reported key missing`() {
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.end(22, keyMissing = true, pairingFailed = false).kind)
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.request("the write", 5, keyMissing = true, pairingFailed = false).kind)
        // A command prints only the text, so the text says what to do and no status number.
        assertEquals(Statuses.FORGOTTEN, Statuses.end(257, keyMissing = true, pairingFailed = false).text)
    }

    @Test
    fun `gatt status reads as pairing failed when android reported the pairing failed`() {
        val end = Statuses.end(257, keyMissing = false, pairingFailed = true)

        assertEquals(RadioErrorKind.PAIRING_FAILED, end.kind)
        assertEquals(RadioErrorKind.PAIRING_FAILED, Statuses.end(19, keyMissing = false, pairingFailed = true).kind)
        // The log reads the number: the library words the operator's line from the kind.
        assertEquals("the pairing failed, and the link ended: Android gave no reason (GATT status 257)", end.text)

        val request = Statuses.request("the subscription to Up", 5, keyMissing = false, pairingFailed = true)
        assertEquals(RadioErrorKind.PAIRING_FAILED, request.kind)
        assertTrue("(GATT status 5)" in request.text, request.text)
        assertEquals(RadioErrorKind.PAIRING_FAILED, Statuses.request("the write", 137, keyMissing = false, pairingFailed = true).kind)
    }

    @Test
    fun `gatt status reads as pairing not accepted when the operator declined the pairing`() {
        val silent = Statuses.pairingNotAccepted("the subscription to Up", status = null)
        assertEquals(RadioErrorKind.PAIRING_NOT_ACCEPTED, silent.kind)
        assertEquals("the pairing made no bond and the link stayed up; Android did not answer the subscription to Up", silent.text)

        // The log reads the number when Android gave one.
        val held = Statuses.pairingNotAccepted("the subscription to Up", status = 137)
        assertEquals(RadioErrorKind.PAIRING_NOT_ACCEPTED, held.kind)
        assertEquals(
            "the pairing made no bond and the link stayed up; the subscription to Up failed: authentication failed (GATT status 137)",
            held.text,
        )
    }

    @Test
    fun `gatt status gives no reason when link ends with status 0`() {
        // Android 13 gives 0 for an end the peer asked for, and the driver reports no end it asked for.
        assertEquals(
            "the pairing failed, and the link ended: Android gave no reason (GATT status 0)",
            Statuses.end(Statuses.SUCCESS, keyMissing = false, pairingFailed = true).text,
        )
    }

    @Test
    fun `gatt status reads as disconnected when link times out as it pairs`() {
        // Range ends a pairing so too, and Android names the timeout.
        listOf(8, 62, 147).forEach { status ->
            assertTrue(Statuses.timedOut(status), "$status")
            assertEquals(RadioErrorKind.DISCONNECTED, Statuses.end(status, keyMissing = false, pairingFailed = true).kind, "$status")
        }
        assertFalse(Statuses.timedOut(257))
    }

    @Test
    fun `gatt status reads as peer forgot bond when android reported both key missing and a failed pairing`() {
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.end(257, keyMissing = true, pairingFailed = true).kind)
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.request("the write", 5, keyMissing = true, pairingFailed = true).kind)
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
                    Statuses.request("the write", status, keyMissing = false, pairingFailed = false).text,
                    Statuses.request("the write", status, keyMissing = true, pairingFailed = false).text,
                    Statuses.end(status, keyMissing = false, pairingFailed = false).text,
                    Statuses.end(status, keyMissing = true, pairingFailed = false).text,
                    Statuses.request("the write", status, keyMissing = false, pairingFailed = true).text,
                    Statuses.end(status, keyMissing = false, pairingFailed = true).text,
                    Statuses.pairingNotAccepted("the write", status).text,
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
