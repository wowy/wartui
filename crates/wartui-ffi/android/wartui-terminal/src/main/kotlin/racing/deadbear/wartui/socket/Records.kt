package racing.deadbear.wartui.socket

import racing.deadbear.wartui.gatt.RadioErrorKind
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
 * little-endian. A string is a `u16` length and its UTF-8 bytes, and bytes a `u16` length and
 * the bytes. A `Boolean` is one byte, 0 or 1. A value that may be absent is one byte, 0 or 1,
 * and then the value when 1.
 *
 * A USB connection opens with [UsbOpen] and a radio's with [RadioHello]. The radio's records are
 * `RadioDriver`'s calls and answers (`racing.deadbear.wartui.gatt`), one record each.
 */
sealed interface Record {
    /** From wartui: hand over the USB device with these ids. */
    data class UsbOpen(
        val vid: Int,
        val pid: Int,
    ) : Record

    /** From the app: the device's descriptor rides the write that carries this. */
    data object UsbGranted : Record

    /** From the app: no descriptor, and why, in words for the operator. */
    data class UsbRefused(
        val why: Refusal,
        val text: String,
    ) : Record

    /** From wartui: this connection is a radio's, for the link service with these UUIDs. */
    data class RadioHello(
        val version: Int,
        val service: String,
        val up: String,
        val down: String,
        val id: Int,
    ) : Record

    data class Recall(
        val request: ULong,
        val key: String,
    ) : Record

    data class Known(
        val request: ULong,
    ) : Record

    data class StartScan(
        val request: ULong,
    ) : Record

    data object StopScan : Record

    data class Connect(
        val request: ULong,
        val peer: String,
    ) : Record

    data class Abandon(
        val peer: String,
    ) : Record

    data class Discover(
        val request: ULong,
        val peer: String,
    ) : Record

    data class Subscribe(
        val request: ULong,
        val peer: String,
    ) : Record

    data class Write(
        val request: ULong,
        val peer: String,
        val withResponse: Boolean,
        val bytes: Blob,
    ) : Record

    data class Close(
        val peer: String,
        val unsubscribe: Boolean,
    ) : Record

    /** From the app: the answer to the request [request]. */
    data class Completed(
        val request: ULong,
        val outcome: Outcome,
    ) : Record

    /** From the app: a device the scan heard. */
    data class Heard(
        val heard: Sighted,
    ) : Record

    /** From the app: one notification from [peer]'s Up. */
    data class Notified(
        val peer: String,
        val bytes: Blob,
    ) : Record

    /** From the app: the link to [peer] dropped. */
    data class Dropped(
        val peer: String,
        val kind: RadioErrorKind,
        val text: String,
    ) : Record
}

/** A request's answer. [Connected] carries the link's MTU, which the binary reads at once. */
sealed interface Outcome {
    data object Done : Outcome

    data class Recalled(
        val known: Boolean,
    ) : Outcome

    data class Known(
        val bridges: List<Sighted>,
    ) : Outcome

    data class Connected(
        val made: Boolean,
        val mtu: Int,
    ) : Outcome

    data class Failed(
        val kind: RadioErrorKind,
        val text: String,
    ) : Outcome
}

/** A device heard or listed. */
data class Sighted(
    val peer: String,
    val id: Blob?,
    val name: String?,
    val live: Boolean,
)

/** Bytes that compare by content, so a record holding them does. */
class Blob(
    val bytes: ByteArray,
) {
    override fun equals(other: Any?) = other is Blob && bytes.contentEquals(other.bytes)

    override fun hashCode() = bytes.contentHashCode()

    override fun toString() = bytes.joinToString("") { "%02x".format(it) }
}

/** Why the app hands over no USB device. */
enum class Refusal(
    val code: Int,
) {
    NoDevice(1),
    Several(2),
    PermissionPending(3),
    PermissionDenied(4),
    OpenFailed(5),
}

/** A frame that is not a record of this layout. */
class RecordException(
    message: String,
) : Exception(message)

object Records {
    private const val USB_OPEN = 0x01
    private const val RADIO_HELLO = 0x02
    private const val RECALL = 0x10
    private const val KNOWN = 0x11
    private const val START_SCAN = 0x12
    private const val STOP_SCAN = 0x13
    private const val CONNECT = 0x14
    private const val ABANDON = 0x15
    private const val DISCOVER = 0x16
    private const val SUBSCRIBE = 0x17
    private const val WRITE = 0x18
    private const val CLOSE = 0x19
    private const val USB_GRANTED = 0x81
    private const val USB_REFUSED = 0x82
    private const val COMPLETED = 0x90
    private const val HEARD = 0x91
    private const val NOTIFIED = 0x92
    private const val DROPPED = 0x93

    private const val DONE = 1
    private const val RECALLED = 2
    private const val LISTED = 3
    private const val CONNECTED = 4
    private const val FAILED = 5

    /** The record's type byte. */
    fun type(record: Record): Int =
        when (record) {
            is Record.UsbOpen -> USB_OPEN
            Record.UsbGranted -> USB_GRANTED
            is Record.UsbRefused -> USB_REFUSED
            is Record.RadioHello -> RADIO_HELLO
            is Record.Recall -> RECALL
            is Record.Known -> KNOWN
            is Record.StartScan -> START_SCAN
            Record.StopScan -> STOP_SCAN
            is Record.Connect -> CONNECT
            is Record.Abandon -> ABANDON
            is Record.Discover -> DISCOVER
            is Record.Subscribe -> SUBSCRIBE
            is Record.Write -> WRITE
            is Record.Close -> CLOSE
            is Record.Completed -> COMPLETED
            is Record.Heard -> HEARD
            is Record.Notified -> NOTIFIED
            is Record.Dropped -> DROPPED
        }

    /** The byte a kind of failure crosses as. */
    fun code(kind: RadioErrorKind): Int =
        when (kind) {
            RadioErrorKind.NO_ADAPTER -> 1
            RadioErrorKind.NOT_BONDED -> 2
            RadioErrorKind.DISCONNECTED -> 3
            RadioErrorKind.NO_SERVICE -> 4
            RadioErrorKind.POWERED_OFF -> 5
            RadioErrorKind.UNAUTHORIZED -> 6
            RadioErrorKind.PEER_FORGOT_BOND -> 7
            RadioErrorKind.OTHER -> 8
        }

    private fun kind(code: Int): RadioErrorKind =
        RadioErrorKind.entries.firstOrNull { code(it) == code } ?: throw RecordException("no failure has the kind $code")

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

            is Record.RadioHello -> {
                body.u8(record.version)
                body.str(record.service)
                body.str(record.up)
                body.str(record.down)
                body.u16(record.id)
            }

            is Record.Recall -> {
                body.u64(record.request)
                body.str(record.key)
            }

            is Record.Known -> {
                body.u64(record.request)
            }

            is Record.StartScan -> {
                body.u64(record.request)
            }

            Record.StopScan -> {}

            is Record.Connect -> {
                body.u64(record.request)
                body.str(record.peer)
            }

            is Record.Abandon -> {
                body.str(record.peer)
            }

            is Record.Discover -> {
                body.u64(record.request)
                body.str(record.peer)
            }

            is Record.Subscribe -> {
                body.u64(record.request)
                body.str(record.peer)
            }

            is Record.Write -> {
                body.u64(record.request)
                body.str(record.peer)
                body.bool(record.withResponse)
                body.blob(record.bytes)
            }

            is Record.Close -> {
                body.str(record.peer)
                body.bool(record.unsubscribe)
            }

            is Record.Completed -> {
                body.u64(record.request)
                outcome(body, record.outcome)
            }

            is Record.Heard -> {
                sighted(body, record.heard)
            }

            is Record.Notified -> {
                body.str(record.peer)
                body.blob(record.bytes)
            }

            is Record.Dropped -> {
                body.str(record.peer)
                body.u8(code(record.kind))
                body.str(record.text)
            }
        }
        // A frame's length is two bytes, and a record that would not fit one is a fault here.
        if (1 + body.size() > 0xFFFF) throw RecordException("a record of ${body.size()} bytes fits no frame")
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
        val record =
            when (val type = reader.u8()) {
                USB_OPEN -> {
                    Record.UsbOpen(reader.u16(), reader.u16())
                }

                USB_GRANTED -> {
                    Record.UsbGranted
                }

                USB_REFUSED -> {
                    val code = reader.u8()
                    val why =
                        Refusal.entries.firstOrNull { it.code == code }
                            ?: throw RecordException("no refusal has the reason $code")
                    Record.UsbRefused(why, reader.str())
                }

                RADIO_HELLO -> {
                    Record.RadioHello(reader.u8(), reader.str(), reader.str(), reader.str(), reader.u16())
                }

                RECALL -> {
                    Record.Recall(reader.u64(), reader.str())
                }

                KNOWN -> {
                    Record.Known(reader.u64())
                }

                START_SCAN -> {
                    Record.StartScan(reader.u64())
                }

                STOP_SCAN -> {
                    Record.StopScan
                }

                CONNECT -> {
                    Record.Connect(reader.u64(), reader.str())
                }

                ABANDON -> {
                    Record.Abandon(reader.str())
                }

                DISCOVER -> {
                    Record.Discover(reader.u64(), reader.str())
                }

                SUBSCRIBE -> {
                    Record.Subscribe(reader.u64(), reader.str())
                }

                WRITE -> {
                    Record.Write(reader.u64(), reader.str(), reader.bool(), reader.blob())
                }

                CLOSE -> {
                    Record.Close(reader.str(), reader.bool())
                }

                COMPLETED -> {
                    Record.Completed(reader.u64(), outcome(reader))
                }

                HEARD -> {
                    Record.Heard(sighted(reader))
                }

                NOTIFIED -> {
                    Record.Notified(reader.str(), reader.blob())
                }

                DROPPED -> {
                    Record.Dropped(reader.str(), kind(reader.u8()), reader.str())
                }

                else -> {
                    throw RecordException("no record has the type $type")
                }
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

    private fun outcome(
        body: Writer,
        outcome: Outcome,
    ) = when (outcome) {
        Outcome.Done -> {
            body.u8(DONE)
        }

        is Outcome.Recalled -> {
            body.u8(RECALLED)
            body.bool(outcome.known)
        }

        is Outcome.Known -> {
            body.u8(LISTED)
            body.u16(outcome.bridges.size)
            outcome.bridges.forEach { sighted(body, it) }
        }

        is Outcome.Connected -> {
            body.u8(CONNECTED)
            body.bool(outcome.made)
            body.u16(outcome.mtu)
        }

        is Outcome.Failed -> {
            body.u8(FAILED)
            body.u8(code(outcome.kind))
            body.str(outcome.text)
        }
    }

    private fun outcome(reader: Reader): Outcome =
        when (val tag = reader.u8()) {
            DONE -> Outcome.Done
            RECALLED -> Outcome.Recalled(reader.bool())
            LISTED -> Outcome.Known(List(reader.u16()) { sighted(reader) })
            CONNECTED -> Outcome.Connected(reader.bool(), reader.u16())
            FAILED -> Outcome.Failed(kind(reader.u8()), reader.str())
            else -> throw RecordException("no outcome has the tag $tag")
        }

    private fun sighted(
        body: Writer,
        heard: Sighted,
    ) {
        body.str(heard.peer)
        body.bool(heard.id != null)
        heard.id?.let { body.blob(it) }
        body.bool(heard.name != null)
        heard.name?.let { body.str(it) }
        body.bool(heard.live)
    }

    private fun sighted(reader: Reader): Sighted {
        val peer = reader.str()
        val id = if (reader.bool()) reader.blob() else null
        val name = if (reader.bool()) reader.str() else null
        return Sighted(peer, id, name, reader.bool())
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

        fun u64(value: ULong) {
            for (shift in 0 until 64 step 8) out.write((value shr shift).toInt() and 0xFF)
        }

        fun bool(value: Boolean) = out.write(if (value) 1 else 0)

        fun bytes(value: ByteArray) = out.write(value, 0, value.size)

        fun blob(value: Blob) {
            if (value.bytes.size > 0xFFFF) throw RecordException("${value.bytes.size} bytes fit no record")
            u16(value.bytes.size)
            bytes(value.bytes)
        }

        fun str(value: String) {
            val utf8 = value.toByteArray(Charsets.UTF_8)
            if (utf8.size > 0xFFFF) throw RecordException("a string of ${utf8.size} bytes fits no record")
            u16(utf8.size)
            bytes(utf8)
        }
    }

    private class Reader(
        private val frame: ByteArray,
    ) {
        private var at = 0

        fun done() = at == frame.size

        fun u8(): Int {
            if (at >= frame.size) throw RecordException("the record's body is short")
            return frame[at++].toInt() and 0xFF
        }

        fun u16(): Int = u8() or (u8() shl 8)

        fun u64(): ULong {
            var value = 0uL
            for (shift in 0 until 64 step 8) value = value or (u8().toULong() shl shift)
            return value
        }

        fun bool(): Boolean =
            when (val byte = u8()) {
                0 -> false
                1 -> true
                else -> throw RecordException("$byte is neither false nor true")
            }

        fun blob(): Blob {
            val length = u16()
            if (frame.size - at < length) throw RecordException("the record's body is short")
            return Blob(frame.copyOfRange(at, at + length)).also { at += length }
        }

        fun str(): String {
            val length = u16()
            if (frame.size - at < length) throw RecordException("the record's body is short")
            // Malformed UTF-8 is refused, where `String(bytes)` would replace it.
            val decoder = Charsets.UTF_8.newDecoder()
            val text =
                try {
                    decoder.decode(java.nio.ByteBuffer.wrap(frame, at, length)).toString()
                } catch (e: java.nio.charset.CharacterCodingException) {
                    throw RecordException("a string is not UTF-8")
                }
            at += length
            return text
        }
    }
}
