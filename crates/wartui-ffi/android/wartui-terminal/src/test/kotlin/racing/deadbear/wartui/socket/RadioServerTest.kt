package racing.deadbear.wartui.socket

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.gatt.Completion
import racing.deadbear.wartui.gatt.Heard
import racing.deadbear.wartui.gatt.LinkUuids
import racing.deadbear.wartui.gatt.RadioDriver
import racing.deadbear.wartui.gatt.RadioError
import racing.deadbear.wartui.gatt.RadioErrorKind
import racing.deadbear.wartui.gatt.RadioSink
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

private const val PEER = "02:00:5E:10:44:C0"

private val HELLO =
    Record.RadioHello(
        version = RadioServer.VERSION,
        service = "f2410001-0000-4000-8000-000000000001",
        up = "f2410002-0000-4000-8000-000000000001",
        down = "f2410003-0000-4000-8000-000000000001",
        id = 0xFE10,
    )

/** A driver that records its calls, and answers from [onCall] as each arrives. */
private class ScriptedDriver : RadioDriver {
    val calls = ArrayList<String>()
    lateinit var sink: RadioSink
    var onCall: (String) -> Unit = {}
    var mtu = 23

    private fun called(call: String) {
        calls.add(call)
        onCall(call)
    }

    override fun pairsOnConnect() = true

    override fun recall(
        request: ULong,
        key: String,
    ) = called("recall $request $key")

    override fun known(request: ULong) = called("known $request")

    override fun startScan(request: ULong) = called("startScan $request")

    override fun stopScan() = called("stopScan")

    override fun connect(
        request: ULong,
        peer: String,
    ) = called("connect $request $peer")

    override fun abandon(peer: String) = called("abandon $peer")

    override fun discover(
        request: ULong,
        peer: String,
    ) = called("discover $request $peer")

    override fun subscribe(
        request: ULong,
        peer: String,
    ) = called("subscribe $request $peer")

    override fun mtu(peer: String) = mtu.toUShort()

    override fun write(
        request: ULong,
        peer: String,
        bytes: ByteArray,
        withResponse: Boolean,
    ) = called("write $request $peer ${Blob(bytes)} $withResponse")

    override fun isConnected(peer: String) = false

    override fun close(
        peer: String,
        unsubscribe: Boolean,
    ) = called("close $peer $unsubscribe")
}

class RadioServerTest {
    private val driver = ScriptedDriver()
    private var uuids: LinkUuids? = null
    private var shutDown = false
    private val output = ByteArrayOutputStream()

    /** Serve a connection that sends [records] after its hello and then ends. What the app wrote. */
    private fun serve(
        hello: Record.RadioHello,
        vararg records: Record,
    ): List<Record> {
        val input = ByteArrayInputStream(records.fold(ByteArray(0)) { all, record -> all + Records.encode(record) })
        val server =
            RadioServer(input, output, { given, sink ->
                uuids = given
                driver.sink = sink
                ServedRadio(driver) { shutDown = true }
            }, log = {})
        server.serve(hello)
        val written = ByteArrayInputStream(output.toByteArray())
        return generateSequence { Records.read(written) }.toList()
    }

    @Test
    fun radio_server_makes_radio_for_the_uuids_when_hello_names_them() {
        serve(HELLO)

        assertEquals(LinkUuids(HELLO.service, HELLO.up, HELLO.down, 0xFE10u), uuids)
    }

    @Test
    fun radio_server_makes_each_call_when_requests_arrive() {
        serve(
            HELLO,
            Record.Recall(1u, PEER),
            Record.Known(2u),
            Record.StartScan(3u),
            Record.StopScan,
            Record.Connect(4u, PEER),
            Record.Abandon(PEER),
            Record.Discover(5u, PEER),
            Record.Subscribe(6u, PEER),
            Record.Write(7u, PEER, withResponse = true, bytes = Blob(byteArrayOf(0x01, 0x02))),
            Record.Close(PEER, unsubscribe = true),
        )

        assertEquals(
            listOf(
                "recall 1 $PEER",
                "known 2",
                "startScan 3",
                "stopScan",
                "connect 4 $PEER",
                "abandon $PEER",
                "discover 5 $PEER",
                "subscribe 6 $PEER",
                "write 7 $PEER 0102 true",
                "close $PEER true",
            ),
            driver.calls,
        )
    }

    @Test
    fun radio_server_sends_mtu_with_the_answer_when_connect_completes() {
        driver.mtu = 185
        driver.onCall = { call ->
            if (call.startsWith("connect")) driver.sink.completed(4u, Completion.Connected(made = true))
        }

        val written = serve(HELLO, Record.Connect(4u, PEER))

        assertEquals(listOf(Record.Completed(4u, Outcome.Connected(made = true, mtu = 185))), written)
    }

    @Test
    fun radio_server_writes_reports_in_order_when_driver_reports() {
        driver.onCall = {
            driver.sink.dropped(PEER, RadioError(RadioErrorKind.DISCONNECTED, "gone"))
            driver.sink.completed(1u, Completion.Failed(RadioError(RadioErrorKind.NOT_BONDED, "no bond")))
            driver.sink.heard(Heard(PEER, byteArrayOf(0x44, 0xC0.toByte()), "wartui", live = true))
            driver.sink.notified(PEER, byteArrayOf(0x0A))
            driver.sink.completed(2u, Completion.Known(listOf(Heard(PEER, null, null, live = false))))
            driver.sink.completed(3u, Completion.Recalled(known = true))
            driver.sink.completed(4u, Completion.Done)
        }

        val written = serve(HELLO, Record.Known(2u))

        assertEquals(
            listOf(
                Record.Dropped(PEER, RadioErrorKind.DISCONNECTED, "gone"),
                Record.Completed(1u, Outcome.Failed(RadioErrorKind.NOT_BONDED, "no bond")),
                Record.Heard(Sighted(PEER, Blob(byteArrayOf(0x44, 0xC0.toByte())), "wartui", live = true)),
                Record.Notified(PEER, Blob(byteArrayOf(0x0A))),
                Record.Completed(2u, Outcome.Known(listOf(Sighted(PEER, null, null, live = false)))),
                Record.Completed(3u, Outcome.Recalled(known = true)),
                Record.Completed(4u, Outcome.Done),
            ),
            written,
        )
    }

    @Test
    fun radio_server_shuts_radio_down_when_connection_ends() {
        serve(HELLO, Record.StartScan(1u))

        assertTrue(shutDown)
    }

    @Test
    fun radio_server_shuts_radio_down_when_binary_sends_a_record_of_the_apps() {
        serve(HELLO, Record.Completed(1u, Outcome.Done), Record.StartScan(2u))

        // The connection ended at the record that is no request, so the scan was never asked for.
        assertTrue(shutDown)
        assertTrue(driver.calls.isEmpty())
    }

    @Test
    fun radio_server_makes_no_radio_when_hello_names_another_version() {
        serve(HELLO.copy(version = RadioServer.VERSION + 1), Record.StartScan(1u))

        assertEquals(null, uuids)
        assertFalse(shutDown)
    }
}
