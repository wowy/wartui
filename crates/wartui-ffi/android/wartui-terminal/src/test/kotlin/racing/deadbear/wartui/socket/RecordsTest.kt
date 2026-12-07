package racing.deadbear.wartui.socket

import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertThrows
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.gatt.RadioErrorKind
import java.io.ByteArrayInputStream
import java.io.File

/** The peers the fixture's samples name, from the range no real device is given. */
private const val PEER = "02:00:5E:10:44:C0"
private const val OTHER_PEER = "02:00:5E:10:A1:B0"

private fun blob(vararg bytes: Int) = Blob(bytes.map { it.toByte() }.toByteArray())

/** One line of the samples both ends are tested against. */
private data class Line(
    val sender: String,
    val type: Int,
    val frame: ByteArray,
)

class RecordsTest {
    /**
     * The fixture's samples, in its order. `crates/wartui/src/app_socket/records.rs` keeps the
     * same list, so a field laid out differently on one end fails that end's test.
     */
    private val samples: List<Pair<String, Record>> =
        listOf(
            "wartui" to Record.UsbOpen(AndroidUsb.CH343_VID, AndroidUsb.CH343_PID),
            "app" to Record.UsbGranted,
            "app" to Record.UsbRefused(Refusal.NoDevice, "no device"),
            "app" to Record.UsbRefused(Refusal.Several, "several"),
            "app" to Record.UsbRefused(Refusal.PermissionPending, "asking"),
            "app" to Record.UsbRefused(Refusal.PermissionDenied, "denied"),
            "app" to Record.UsbRefused(Refusal.OpenFailed, "open failed"),
            "app" to Record.UsbRefused(Refusal.OpenFailed, "café"),
            "wartui" to
                Record.RadioHello(
                    version = 1,
                    service = "f2410001-d870-4eb6-a5a0-ed645732a877",
                    up = "f2410002-d870-4eb6-a5a0-ed645732a877",
                    down = "f2410003-d870-4eb6-a5a0-ed645732a877",
                    id = 0x5754,
                ),
            "wartui" to Record.Recall(1u, PEER),
            "wartui" to Record.Known(2u),
            "wartui" to Record.StartScan(3u),
            "wartui" to Record.StopScan,
            "wartui" to Record.Connect(4u, PEER),
            "wartui" to Record.Abandon(PEER),
            "wartui" to Record.Discover(0x0102030405060708u, PEER),
            "wartui" to Record.Subscribe(6u, PEER),
            "wartui" to Record.Write(7u, PEER, withResponse = true, bytes = blob(0x00, 0x05, 0xA1)),
            "wartui" to Record.Write(8u, PEER, withResponse = false, bytes = blob(0xFF, 0x10)),
            "wartui" to Record.Close(PEER, unsubscribe = true),
            "wartui" to Record.Close(PEER, unsubscribe = false),
            "app" to Record.Completed(1u, Outcome.Done),
            "app" to Record.Completed(2u, Outcome.Recalled(known = true)),
            "app" to Record.Completed(3u, Outcome.Recalled(known = false)),
            "app" to Record.Completed(4u, Outcome.Known(emptyList())),
            "app" to
                Record.Completed(
                    5u,
                    Outcome.Known(
                        listOf(
                            Sighted(PEER, blob(0x44, 0xC0), "wartui 44:C0", live = true),
                            Sighted(OTHER_PEER, id = null, name = null, live = false),
                        ),
                    ),
                ),
            "app" to Record.Completed(6u, Outcome.Connected(made = true, mtu = 185)),
            "app" to Record.Completed(7u, Outcome.Connected(made = false, mtu = 23)),
            "app" to Record.Completed(8u, Outcome.Failed(RadioErrorKind.NO_SERVICE, "no wartui service")),
            "app" to Record.Heard(Sighted(PEER, blob(0x44, 0xC0), "wartui 44:C0", live = true)),
            "app" to Record.Heard(Sighted(PEER, id = null, name = null, live = false)),
            "app" to Record.Notified(PEER, blob(0x00, 0x2A, 0xFF)),
            "app" to Record.Dropped(PEER, RadioErrorKind.DISCONNECTED, "the link dropped"),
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
    fun app_records_reject_bool_when_byte_is_not_zero_or_one() {
        // A `Close` whose `unsubscribe` is 2.
        val frame = Records.encode(Record.Close(PEER, unsubscribe = true))
        frame[frame.size - 1] = 0x02

        assertThrows(RecordException::class.java) { Records.decode(frame) }
    }

    @Test
    fun app_records_reject_outcome_when_tag_is_unknown() {
        val frame = Records.encode(Record.Completed(1u, Outcome.Done))
        frame[frame.size - 1] = 0x09

        assertThrows(RecordException::class.java) { Records.decode(frame) }
    }

    @Test
    fun app_records_round_trip_every_error_kind_when_encoded() {
        RadioErrorKind.entries.forEach { kind ->
            val record = Record.Dropped(PEER, kind, "why")
            assertEquals(record, Records.decode(Records.encode(record)))
        }
        // The bytes are the binary's: 1 NoAdapter through 8 Other, in the binding's order.
        assertEquals((1..8).toList(), RadioErrorKind.entries.map(Records::code))
    }

    @Test
    fun app_records_reject_error_when_kind_is_unknown() {
        val frame = Records.encode(Record.Completed(1u, Outcome.Failed(RadioErrorKind.OTHER, "")))
        // The kind is the byte before the empty text's two-byte length.
        frame[frame.size - 3] = 0x09

        assertThrows(RecordException::class.java) { Records.decode(frame) }
    }

    @Test
    fun app_records_refuse_to_encode_when_record_fits_no_frame() {
        val record = Record.Notified(PEER, Blob(ByteArray(0xFFF0)))

        assertThrows(RecordException::class.java) { Records.encode(record) }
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
