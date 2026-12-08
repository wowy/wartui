package racing.deadbear.wartui.gatt

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import java.util.UUID

class StatusesTest {
    @Test
    fun gatt_status_reads_as_not_bonded_when_peer_answers_authentication_or_encryption() {
        assertEquals(RadioErrorKind.NOT_BONDED, Statuses.request("the write", 5, keyMissing = false).kind)
        assertEquals(RadioErrorKind.NOT_BONDED, Statuses.request("the write", 15, keyMissing = false).kind)
    }

    @Test
    fun gatt_status_reads_as_other_when_request_fails_for_another_reason() {
        val error = Statuses.request("the write", 133, keyMissing = false)

        assertEquals(RadioErrorKind.OTHER, error.kind)
        // The number is in the words, since the bench reads it from the log.
        assertTrue("133" in error.text, error.text)
    }

    @Test
    fun gatt_status_reads_as_disconnected_when_link_ends() {
        // 8 ends a link as a timeout, where it answers a request as an authorization failure.
        assertEquals(RadioErrorKind.DISCONNECTED, Statuses.end(8, keyMissing = false).kind)
        assertEquals(RadioErrorKind.DISCONNECTED, Statuses.end(999, keyMissing = false).kind)
    }

    @Test
    fun gatt_status_reads_as_peer_forgot_bond_when_android_reported_key_missing() {
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.end(22, keyMissing = true).kind)
        assertEquals(RadioErrorKind.PEER_FORGOT_BOND, Statuses.request("the write", 5, keyMissing = true).kind)
        // A command prints only the text, so the text says what to do and no status number.
        assertEquals(Statuses.FORGOTTEN, Statuses.end(257, keyMissing = true).text)
    }

    @Test
    fun statuses_name_the_wait_when_android_refuses_a_scan_as_too_frequent() {
        val error = Statuses.scan(6)

        assertEquals(RadioErrorKind.OTHER, error.kind)
        assertTrue("five scans in 30 seconds" in error.text, error.text)
        assertTrue(error.text.endsWith("(scan error 6)"), error.text)
    }

    @Test
    fun statuses_give_the_number_when_android_refuses_a_scan_with_an_unknown_error() {
        assertEquals("Android refused the scan: scan error 9", Statuses.scan(9).text)
    }

    @Test
    fun short_uuid_is_read_when_uuid_is_on_the_bluetooth_base() {
        assertEquals(0xFE10, shortUuid(UUID.fromString("0000fe10-0000-1000-8000-00805f9b34fb")))
    }

    @Test
    fun short_uuid_is_absent_when_uuid_is_not_on_the_bluetooth_base() {
        assertNull(shortUuid(UUID.fromString("f2410001-0000-4000-8000-000000000001")))
        // A 32-bit UUID on the base is not a 16-bit one.
        assertNull(shortUuid(UUID.fromString("0001fe10-0000-1000-8000-00805f9b34fb")))
    }
}
