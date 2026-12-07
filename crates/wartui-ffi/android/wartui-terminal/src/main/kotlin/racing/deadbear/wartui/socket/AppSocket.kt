package racing.deadbear.wartui.socket

import android.net.LocalServerSocket
import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.os.Process
import android.util.Log
import racing.deadbear.wartui.gatt.LinkUuids
import racing.deadbear.wartui.gatt.RadioSink
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

/**
 * The socket the `wartui` binary connects back to, at a path in the app's private storage.
 *
 * The binary is the app's child, yet shares nothing with it: the terminal widget closes every
 * descriptor the child would inherit. Each run of the binary opens connections of its own, and a
 * connection's first record names what it is for.
 */
class AppSocket(
    private val path: String,
    private val usb: UsbGate,
    private val radio: (LinkUuids, RadioSink) -> ServedRadio,
) {
    /** Kept so the listening socket is not collected, and closed, while the app runs. */
    private var listening: LocalServerSocket? = null
    private var bound: LocalSocket? = null

    /** Listen, and serve every connection on a thread of its own. */
    @Throws(IOException::class)
    fun start() {
        // A socket file left by an earlier run of the app refuses the bind.
        File(path).delete()
        val socket = LocalSocket(LocalSocket.SOCKET_STREAM)
        socket.bind(LocalSocketAddress(path, LocalSocketAddress.Namespace.FILESYSTEM))
        val server = LocalServerSocket(socket.fileDescriptor)
        bound = socket
        listening = server
        thread(name = "wartui-socket", isDaemon = true) {
            while (true) {
                val connection =
                    try {
                        server.accept()
                    } catch (e: IOException) {
                        Log.w(TAG, "the app's socket stopped accepting", e)
                        break
                    }
                thread(name = "wartui-connection", isDaemon = true) { serve(connection) }
            }
        }
    }

    private fun serve(connection: LocalSocket) {
        try {
            connection.use {
                // The path is in private storage, and this holds for a socket that is not.
                if (connection.peerCredentials.uid != Process.myUid()) return
                when (val first = Records.read(connection.inputStream)) {
                    is Record.UsbOpen -> {
                        serveUsb(connection, first)
                    }

                    is Record.RadioHello -> {
                        val server =
                            RadioServer(connection.inputStream, connection.outputStream, radio) {
                                Log.i(RADIO_TAG, it)
                            }
                        server.serve(first)
                    }

                    else -> {
                        Log.w(TAG, "a connection opened with $first, which names no purpose")
                    }
                }
            }
        } catch (e: IOException) {
            Log.w(TAG, "a connection ended early", e)
        } catch (e: RecordException) {
            Log.w(TAG, "a connection sent what is no record", e)
        }
    }

    /**
     * Answer one request for the USB device. A granted connection then stays open for as long
     * as the grant holds, and its end is when the app lets the device go. The binary ends it by
     * exiting. The app ends it when the device is unplugged, which is how the binary learns that
     * its descriptor is dead and asks again: plugged back in, the device is another.
     */
    private fun serveUsb(
        connection: LocalSocket,
        open: Record.UsbOpen,
    ) {
        // Shutting the read down ends the wait below from the thread Android reports the unplug on.
        when (val answer = usb.request(open.vid, open.pid) { runCatching { connection.shutdownInput() } }) {
            is UsbAnswer.Refused -> {
                connection.outputStream.write(Records.encode(Record.UsbRefused(answer.why, answer.text)))
                connection.outputStream.flush()
            }

            is UsbAnswer.Granted -> {
                try {
                    // The descriptor crosses with the next write, as ancillary data.
                    connection.setFileDescriptorsForSend(arrayOf(answer.device.descriptor))
                    connection.outputStream.write(Records.encode(Record.UsbGranted))
                    connection.outputStream.flush()
                    connection.setFileDescriptorsForSend(null)
                    while (connection.inputStream.read() >= 0) {
                        // The binary sends nothing more. Its exit ends the read, or the unplug does.
                    }
                } finally {
                    answer.device.close()
                }
            }
        }
    }

    private companion object {
        const val TAG = "wartui-socket"
        const val RADIO_TAG = "wartui-radio"
    }
}
