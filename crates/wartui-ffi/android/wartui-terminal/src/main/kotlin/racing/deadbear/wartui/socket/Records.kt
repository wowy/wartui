package racing.deadbear.wartui.socket

import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.InputStream

/**
 * The records the app and the `wartui` binary exchange over the app's socket.
 *
 * The terminal widget closes every descriptor a child would inherit, so the binary connects back
 * to a socket named in its environment. A connection's first record names its purpose. The
 * layout is `crates/wartui/src/app_socket/records.rs`'s, and both ends are tested against one
 * list of samples, `crates/wartui/tests/app_socket_records.txt`.
 *
 * A frame is a `u16` length of what follows, a `u8` type, then the body. Integers are
 * little-endian, and a string is a `u16` length and its UTF-8 bytes.
 */
sealed interface Record {
    /** From wartui: hand over the USB device with these ids. */
    data class UsbOpen(val vid: Int, val pid: Int) : Record

    /** From the app: the device's descriptor rides the write that carries this. */
    data object UsbGranted : Record

    /** From the app: no descriptor, and why, in words for the operator. */
    data class UsbRefused(val why: Refusal, val text: String) : Record
}

/** Why the app hands over no USB device. */
enum class Refusal(val code: Int) {
    NoDevice(1),
    Several(2),
    PermissionPending(3),
    PermissionDenied(4),
    OpenFailed(5),
}

/** A frame that is not a record of this layout. */
class RecordException(message: String) : Exception(message)

object Records {
    private const val USB_OPEN = 0x01
    private const val USB_GRANTED = 0x81
    private const val USB_REFUSED = 0x82

    /** The record's type byte. */
    fun type(record: Record): Int = when (record) {
        is Record.UsbOpen -> USB_OPEN
        Record.UsbGranted -> USB_GRANTED
        is Record.UsbRefused -> USB_REFUSED
    }

    /** The whole frame, its length first. */
    fun encode(record: Record): ByteArray {
        val body = Writer()
        when (record) {
            is Record.UsbOpen -> {
                body.u16(record.vid)
                body.u16(record.pid)
            }
            Record.UsbGranted -> {}
            is Record.UsbRefused -> {
                body.u8(record.why.code)
                body.str(record.text)
            }
        }
        val frame = Writer()
        frame.u16(1 + body.size())
        frame.u8(type(record))
        frame.bytes(body.toByteArray())
        return frame.toByteArray()
    }

    /** The record a whole frame holds, its length first. */
    fun decode(frame: ByteArray): Record {
        val reader = Reader(frame)
        val length = reader.u16()
        if (length != frame.size - 2) throw RecordException("a frame of ${frame.size} bytes says it holds $length")
        val record = when (val type = reader.u8()) {
            USB_OPEN -> Record.UsbOpen(reader.u16(), reader.u16())
            USB_GRANTED -> Record.UsbGranted
            USB_REFUSED -> {
                val code = reader.u8()
                val why = Refusal.entries.firstOrNull { it.code == code }
                    ?: throw RecordException("no refusal has the reason $code")
                Record.UsbRefused(why, reader.str())
            }
            else -> throw RecordException("no record has the type $type")
        }
        if (!reader.done()) throw RecordException("bytes follow the record's body")
        return record
    }

    /** The next record of [input], or nothing when it ends before one starts. */
    fun read(input: InputStream): Record? {
        val low = input.read()
        if (low < 0) return null
        val high = input.read()
        if (high < 0) throw EOFException("the stream ended inside a frame's length")
        val length = low or (high shl 8)
        val rest = ByteArray(length)
        var filled = 0
        while (filled < length) {
            val read = input.read(rest, filled, length - filled)
            if (read < 0) throw EOFException("the stream ended inside a frame")
            filled += read
        }
        return decode(byteArrayOf(low.toByte(), high.toByte()) + rest)
    }

    private class Writer {
        private val out = ByteArrayOutputStream()

        fun size() = out.size()

        fun toByteArray(): ByteArray = out.toByteArray()

        fun u8(value: Int) {
            require(value in 0..0xFF) { "$value does not fit a byte" }
            out.write(value)
        }

        fun u16(value: Int) {
            require(value in 0..0xFFFF) { "$value does not fit two bytes" }
            out.write(value and 0xFF)
            out.write(value shr 8)
        }

        fun bytes(value: ByteArray) = out.write(value, 0, value.size)

        fun str(value: String) {
            val utf8 = value.toByteArray(Charsets.UTF_8)
            u16(utf8.size)
            bytes(utf8)
        }
    }

    private class Reader(private val frame: ByteArray) {
        private var at = 0

        fun done() = at == frame.size

        fun u8(): Int {
            if (at >= frame.size) throw RecordException("the record's body is short")
            return frame[at++].toInt() and 0xFF
        }

        fun u16(): Int = u8() or (u8() shl 8)

        fun str(): String {
            val length = u16()
            if (frame.size - at < length) throw RecordException("the record's body is short")
            // Malformed UTF-8 is refused, where `String(bytes)` would replace it.
            val decoder = Charsets.UTF_8.newDecoder()
            val text = try {
                decoder.decode(java.nio.ByteBuffer.wrap(frame, at, length)).toString()
            } catch (e: java.nio.charset.CharacterCodingException) {
                throw RecordException("a string is not UTF-8")
            }
            at += length
            return text
        }
    }
}
