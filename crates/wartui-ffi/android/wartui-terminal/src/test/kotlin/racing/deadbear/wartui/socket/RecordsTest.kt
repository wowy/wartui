package racing.deadbear.wartui.socket

import java.io.ByteArrayInputStream
import java.io.File
import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertThrows
import org.junit.jupiter.api.Test

/** One line of the samples both ends are tested against. */
private data class Line(val sender: String, val type: Int, val frame: ByteArray)

class RecordsTest {
    /**
     * The fixture's samples, in its order. `crates/wartui/src/app_socket/records.rs` keeps the
     * same list, so a field laid out differently on one end fails that end's test.
     */
    private val samples: List<Pair<String, Record>> = listOf(
        "wartui" to Record.UsbOpen(AndroidUsb.CH343_VID, AndroidUsb.CH343_PID),
        "app" to Record.UsbGranted,
        "app" to Record.UsbRefused(Refusal.NoDevice, "no device"),
        "app" to Record.UsbRefused(Refusal.Several, "several"),
        "app" to Record.UsbRefused(Refusal.PermissionPending, "asking"),
        "app" to Record.UsbRefused(Refusal.PermissionDenied, "denied"),
        "app" to Record.UsbRefused(Refusal.OpenFailed, "open failed"),
        "app" to Record.UsbRefused(Refusal.OpenFailed, "café"),
    )

    private fun fixture(): List<Line> {
        val lines = File(System.getProperty("wartui.records")!!).readLines()
        assertEquals("records-version 1", lines.first())
        return lines.drop(1).filterNot { it.startsWith("#") || it.isBlank() }.map { line ->
            val (sender, type, hex) = line.split(" ")
            Line(sender, type.toInt(16), hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray())
        }
    }

    @Test
    fun app_records_match_fixture_when_samples_are_encoded() {
        val lines = fixture()
        assertEquals(lines.size, samples.size)
        lines.zip(samples).forEach { (line, sample) ->
            val (sender, record) = sample
            assertEquals(line.sender, sender, "$record")
            assertEquals(line.type, Records.type(record), "$record")
            assertArrayEquals(line.frame, Records.encode(record), "$record")
        }
    }

    @Test
    fun app_records_decode_to_samples_when_fixture_is_read() {
        fixture().zip(samples).forEach { (line, sample) ->
            assertEquals(sample.second, Records.decode(line.frame))
        }
    }

    @Test
    fun app_records_reject_record_when_type_is_unknown() {
        assertThrows(RecordException::class.java) { Records.decode(byteArrayOf(0x01, 0x00, 0x7F)) }
    }

    @Test
    fun app_records_reject_record_when_body_is_short() {
        // A `UsbOpen` with its product id cut to one byte.
        assertThrows(RecordException::class.java) {
            Records.decode(byteArrayOf(0x04, 0x00, 0x01, 0x86.toByte(), 0x1A, 0xD3.toByte()))
        }
    }

    @Test
    fun app_records_reject_record_when_bytes_follow_body() {
        // A `UsbGranted`, whose body is empty, with a byte in it.
        assertThrows(RecordException::class.java) { Records.decode(byteArrayOf(0x02, 0x00, 0x81.toByte(), 0x00)) }
    }

    @Test
    fun app_records_reject_refusal_when_reason_is_unknown() {
        assertThrows(RecordException::class.java) {
            Records.decode(byteArrayOf(0x04, 0x00, 0x82.toByte(), 0x09, 0x00, 0x00))
        }
    }

    @Test
    fun app_records_reject_frame_when_length_disagrees_with_it() {
        assertThrows(RecordException::class.java) { Records.decode(byteArrayOf(0x05, 0x00, 0x81.toByte())) }
    }

    @Test
    fun app_records_read_one_record_when_stream_holds_several() {
        val first = Records.encode(Record.UsbGranted)
        val second = Records.encode(Record.UsbRefused(Refusal.NoDevice, "no device"))
        val stream = ByteArrayInputStream(first + second)

        assertEquals(Record.UsbGranted, Records.read(stream))
        assertEquals(Record.UsbRefused(Refusal.NoDevice, "no device"), Records.read(stream))
        // The stream ended between records, which is how a connection closes.
        assertNull(Records.read(stream))
    }
}
