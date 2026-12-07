package racing.deadbear.wartui.socket

import racing.deadbear.wartui.gatt.Completion
import racing.deadbear.wartui.gatt.Heard
import racing.deadbear.wartui.gatt.LinkUuids
import racing.deadbear.wartui.gatt.RadioDriver
import racing.deadbear.wartui.gatt.RadioError
import racing.deadbear.wartui.gatt.RadioSink
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import kotlin.concurrent.thread

/** A radio made for one connection: its driver, and how the app lets go of it. */
class ServedRadio(
    val driver: RadioDriver,
    val shutdown: () -> Unit,
)

/**
 * One radio connection: the binary's records become calls on a driver, and what the driver
 * reports becomes records.
 *
 * The binary holds the library's `Radio`, which a phone app would hold in its own process, so
 * each `RadioDriver` call crosses as one record and each report as one back. A `Connected`
 * answer also carries the link's MTU, which the binary's end of the driver must answer at once.
 *
 * Reports come from the driver's thread and are written by one thread here, in the order they
 * were made, so a drop still precedes the answer to a later connect. The connection's end, by
 * the binary's exit or by anything that is no record, shuts the radio down: every link closed.
 *
 * [log] takes a line for the app's log, so the class runs off a phone.
 */
class RadioServer(
    private val input: InputStream,
    private val output: OutputStream,
    private val make: (LinkUuids, RadioSink) -> ServedRadio,
    private val log: (String) -> Unit,
) {
    /** What waits to be written. An empty frame ends the writer. */
    private val outgoing = LinkedBlockingQueue<ByteArray>()

    /** The peer each connect waiting on its answer asked for, whose MTU the answer carries. */
    private val connecting = ConcurrentHashMap<ULong, String>()

    private lateinit var driver: RadioDriver

    /** Serve the connection [hello] opened, until it ends. */
    fun serve(hello: Record.RadioHello) {
        if (hello.version != VERSION) {
            log("the binary speaks radio version ${hello.version}, and this app $VERSION")
            return
        }
        val uuids = LinkUuids(hello.service, hello.up, hello.down, hello.id.toUShort())
        val radio = make(uuids, Sink())
        driver = radio.driver
        val writer = thread(name = "wartui-radio-writer", isDaemon = true) { write() }
        try {
            while (true) {
                val record = Records.read(input) ?: break
                if (!call(record)) {
                    log("the binary sent $record, which is no radio request")
                    break
                }
            }
        } catch (e: IOException) {
            log("the radio connection ended: $e")
        } catch (e: RecordException) {
            log("the binary sent what is no record: ${e.message}")
        } finally {
            radio.shutdown()
            outgoing.put(END)
            writer.join()
        }
    }

    /** Make the call [record] is. False when it is not one of the binary's requests. */
    private fun call(record: Record): Boolean {
        when (record) {
            is Record.Recall -> {
                driver.recall(record.request, record.key)
            }

            is Record.Known -> {
                driver.known(record.request)
            }

            is Record.StartScan -> {
                driver.startScan(record.request)
            }

            Record.StopScan -> {
                driver.stopScan()
            }

            is Record.Connect -> {
                connecting[record.request] = record.peer
                driver.connect(record.request, record.peer)
            }

            is Record.Abandon -> {
                driver.abandon(record.peer)
            }

            is Record.Discover -> {
                driver.discover(record.request, record.peer)
            }

            is Record.Subscribe -> {
                driver.subscribe(record.request, record.peer)
            }

            is Record.Write -> {
                driver.write(record.request, record.peer, record.bytes.bytes, record.withResponse)
            }

            is Record.Close -> {
                driver.close(record.peer, record.unsubscribe)
            }

            is Record.UsbOpen, Record.UsbGranted, is Record.UsbRefused, is Record.RadioHello,
            is Record.Completed, is Record.Heard, is Record.Notified, is Record.Dropped,
            -> {
                return false
            }
        }
        return true
    }

    private fun write() {
        try {
            while (true) {
                val frame = outgoing.take()
                if (frame.isEmpty()) return
                output.write(frame)
                output.flush()
            }
        } catch (e: IOException) {
            // The binary went. The reader sees the same end and shuts the radio down.
            log("the radio connection took no more: $e")
        }
    }

    private fun send(record: Record) {
        try {
            outgoing.put(Records.encode(record))
        } catch (e: RecordException) {
            log("a report fits no record: ${e.message}")
        }
    }

    private inner class Sink : RadioSink {
        override fun completed(
            request: ULong,
            outcome: Completion,
        ) {
            val peer = connecting.remove(request)
            val crossing =
                when (outcome) {
                    Completion.Done -> {
                        Outcome.Done
                    }

                    is Completion.Recalled -> {
                        Outcome.Recalled(outcome.known)
                    }

                    is Completion.Known -> {
                        Outcome.Known(outcome.bridges.map(::sighted))
                    }

                    is Completion.Connected -> {
                        val mtu = peer?.let { driver.mtu(it).toInt() } ?: MIN_MTU
                        Outcome.Connected(outcome.made, mtu)
                    }

                    is Completion.Failed -> {
                        Outcome.Failed(outcome.error.kind, outcome.error.text)
                    }
                }
            send(Record.Completed(request, crossing))
        }

        override fun heard(device: Heard) = send(Record.Heard(sighted(device)))

        override fun notified(
            peer: String,
            bytes: ByteArray,
        ) = send(Record.Notified(peer, Blob(bytes)))

        override fun dropped(
            peer: String,
            error: RadioError,
        ) = send(Record.Dropped(peer, error.kind, error.text))
    }

    private fun sighted(device: Heard) = Sighted(device.peer, device.id?.let(::Blob), device.name, device.live)

    companion object {
        /** The radio records' version, which `RadioHello` names. */
        const val VERSION = 1

        private const val MIN_MTU = 23
        private val END = ByteArray(0)
    }
}
