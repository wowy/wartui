package racing.deadbear.wartui.gatt

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

/** The adapter contract of `crates/wartui-ffi/README.md`, against a scripted Android. */
class GattDriverTest {
    private val stack = FakeStack()
    private val serial = ManualSerial()
    private val sink = RecordingSink()
    private val driver = GattDriver(stack, serial, UUIDS).also { it.attach(sink) }

    /** A link to [PEER] that is up at [mtu], its connect answered as request 1. */
    private fun connected(mtu: Int = 185): FakeLink {
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.last()
        link.events.connected()
        link.events.mtu(mtu, Statuses.SUCCESS)
        serial.drain()
        return link
    }

    @Test
    fun gatt_driver_does_nothing_before_returning_when_called() {
        driver.connect(1u, PEER)

        // The call only queued its work: Android is asked on the driver's thread.
        assertTrue(stack.links.isEmpty())
        assertTrue(sink.reports.isEmpty())
    }

    @Test
    fun gatt_driver_asks_for_mtu_before_answering_when_link_connects() {
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.single()
        link.events.connected()
        serial.drain()

        // Connected, and asked for more, but not yet answered.
        assertEquals(listOf("mtu ${GattDriver.WANTED_MTU}"), link.asked)
        assertTrue(sink.reports.isEmpty())
        assertFalse(driver.isConnected(PEER))

        link.events.mtu(185, Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
        assertEquals(185.toUShort(), driver.mtu(PEER))
        assertTrue(driver.isConnected(PEER))
    }

    @Test
    fun gatt_driver_keeps_minimum_mtu_when_android_refuses_the_request() {
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.single()
        link.refuses.add("mtu")
        link.events.connected()
        serial.drain()

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
        assertEquals(23.toUShort(), driver.mtu(PEER))
    }

    @Test
    fun gatt_driver_keeps_minimum_mtu_when_android_fails_the_request_and_link_stays() {
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.single()
        link.events.connected()
        link.events.mtu(23, 133)
        serial.drain()

        // Not yet: a failed request is how Android first says a link is ending.
        assertTrue(sink.reports.isEmpty())
        serial.advance(GattDriver.MTU_END_WITHIN_MS)

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
        assertEquals(23.toUShort(), driver.mtu(PEER))
    }

    @Test
    fun gatt_driver_fails_connect_as_peer_forgot_bond_when_mtu_request_fails_and_link_ends() {
        stack.bonded.add(PEER)
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.single()
        link.events.connected()
        serial.drain()

        // A Pixel 8 on Android 17, against a bridge that cleared its bonds: all within 10 ms.
        link.events.mtu(23, 133)
        link.events.disconnected(257)
        link.events.keyMissing()
        serial.advance(GattDriver.MTU_END_WITHIN_MS)

        // The connect fails, once, and no link was ever up to drop.
        assertEquals(listOf("1 Failed(PEER_FORGOT_BOND)"), sink.reports)
        assertFalse(driver.isConnected(PEER))
    }

    @Test
    fun gatt_driver_reads_minimum_mtu_when_peer_has_no_link() {
        assertEquals(23.toUShort(), driver.mtu(PEER))
        assertFalse(driver.isConnected(PEER))
    }

    @Test
    fun gatt_driver_says_link_was_found_when_android_already_held_one() {
        stack.linked.add(PEER)

        connected()

        assertEquals(listOf("1 Connected(made=false)"), sink.reports)
    }

    @Test
    fun gatt_driver_fails_connect_when_link_never_comes_up() {
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.single()

        link.events.disconnected(133)
        serial.drain()

        // A failed connect is the request's failure, not a drop: no link was reported up.
        assertEquals(listOf("1 Failed(DISCONNECTED)"), sink.reports)
        assertEquals(listOf("close"), link.asked)
    }

    @Test
    fun gatt_driver_fails_connect_when_android_has_no_such_device() {
        stack.absent.add(PEER)

        driver.connect(1u, PEER)
        serial.drain()

        assertEquals(listOf("1 Failed(OTHER)"), sink.reports)
    }

    @Test
    fun gatt_driver_fails_request_when_bluetooth_is_unusable() {
        stack.unusable = RadioError(RadioErrorKind.POWERED_OFF, "off")

        driver.recall(1u, PEER)
        driver.known(2u)
        driver.startScan(3u)
        driver.connect(4u, PEER)
        serial.drain()

        assertEquals(
            listOf("1 Failed(POWERED_OFF)", "2 Failed(POWERED_OFF)", "3 Failed(POWERED_OFF)", "4 Failed(POWERED_OFF)"),
            sink.reports,
        )
        assertTrue(stack.links.isEmpty())
    }

    @Test
    fun gatt_driver_runs_one_operation_at_a_time_when_several_are_asked() {
        val link = connected()
        link.asked.clear()
        sink.reports.clear()

        driver.discover(2u, PEER)
        driver.subscribe(3u, PEER)
        driver.write(4u, PEER, byteArrayOf(0x01, 0x02), withResponse = false)
        serial.drain()

        // Android refuses a second operation while one runs, so only the first has started.
        assertEquals(listOf("discover"), link.asked)

        link.events.discovered(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("discover", "subscribe"), link.asked)

        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("discover", "subscribe", "write 0102 command"), link.asked)

        link.events.written(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("2 Done", "3 Done", "4 Done"), sink.reports)
    }

    @Test
    fun gatt_driver_answers_no_service_when_discovery_finds_none() {
        val link = connected()
        link.finds = false

        driver.discover(2u, PEER)
        serial.drain()
        link.events.discovered(Statuses.SUCCESS)
        serial.drain()

        assertEquals("2 Failed(NO_SERVICE)", sink.reports.last())
    }

    @Test
    fun gatt_driver_answers_not_bonded_when_peer_refuses_subscription_for_authentication() {
        val link = connected()

        driver.subscribe(2u, PEER)
        serial.drain()
        link.events.subscribed(5)
        serial.drain()

        assertEquals("2 Failed(NOT_BONDED)", sink.reports.last())
    }

    @Test
    fun gatt_driver_answers_peer_forgot_bond_when_android_reports_key_missing() {
        val link = connected()

        driver.subscribe(2u, PEER)
        serial.drain()
        link.events.keyMissing()
        link.events.disconnected(22)
        serial.drain()

        assertEquals(listOf("dropped $PEER PEER_FORGOT_BOND", "2 Failed(PEER_FORGOT_BOND)"), sink.reports.drop(1))
    }

    @Test
    fun gatt_driver_answers_peer_forgot_bond_when_android_says_so_after_the_drop() {
        stack.bonded.add(PEER)
        val link = connected()
        sink.reports.clear()

        // Android 17's order when a bridge cleared its bonds: the link ends with a status that
        // names no cause, and the failed encryption is broadcast after it.
        link.events.disconnected(257)
        driver.discover(2u, PEER)
        serial.drain()
        assertTrue(sink.reports.isEmpty())

        link.events.keyMissing()
        serial.drain()

        assertEquals(listOf("dropped $PEER PEER_FORGOT_BOND", "2 Failed(PEER_FORGOT_BOND)"), sink.reports)
        assertEquals(listOf("close"), link.asked.takeLast(1))
    }

    @Test
    fun gatt_driver_fails_request_with_the_drops_error_when_it_arrives_after_the_drop() {
        stack.bonded.add(PEER)
        val link = connected()
        link.events.keyMissing()
        link.events.disconnected(257)
        serial.drain()
        sink.reports.clear()

        // The library asked before it heard of the drop.
        driver.discover(2u, PEER)
        serial.drain()

        assertEquals(listOf("2 Failed(PEER_FORGOT_BOND)"), sink.reports)
    }

    @Test
    fun gatt_driver_forgets_why_a_link_dropped_when_peer_is_connected_again() {
        stack.bonded.add(PEER)
        val old = connected()
        old.events.keyMissing()
        old.events.disconnected(257)
        serial.drain()
        val next = connected()
        driver.close(PEER, unsubscribe = false)
        serial.drain()
        sink.reports.clear()

        driver.discover(3u, PEER)
        serial.drain()

        assertEquals(listOf("3 Failed(DISCONNECTED)"), sink.reports)
        assertTrue("disconnect" in next.asked)
    }

    @Test
    fun gatt_driver_reports_plain_drop_when_android_says_nothing_of_a_bonded_peers_bond() {
        stack.bonded.add(PEER)
        val link = connected()
        sink.reports.clear()

        link.events.disconnected(257)
        serial.drain()
        assertFalse(driver.isConnected(PEER))
        serial.advance(GattDriver.BOND_WORD_WITHIN_MS)

        assertEquals(listOf("dropped $PEER DISCONNECTED"), sink.reports)

        // Android's word after the wait changes nothing: the end is reported once.
        link.events.keyMissing()
        serial.drain()
        assertEquals(1, sink.reports.size)
    }

    @Test
    fun gatt_driver_reports_drop_at_once_when_bonded_peers_link_ends_at_this_phones_asking() {
        stack.bonded.add(PEER)
        val link = connected()
        sink.reports.clear()

        link.events.disconnected(Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED"), sink.reports)
    }

    @Test
    fun gatt_driver_reports_drop_before_answering_when_connect_follows_a_bonded_peers_drop() {
        stack.bonded.add(PEER)
        val old = connected()
        sink.reports.clear()

        old.events.disconnected(257)
        driver.connect(2u, PEER)
        serial.drain()
        val next = stack.links.last()
        next.events.connected()
        next.events.mtu(185, Statuses.SUCCESS)
        serial.advance(GattDriver.BOND_WORD_WITHIN_MS)

        // The connect ends the wait, and the wait's own end says nothing of the new link.
        assertEquals(listOf("dropped $PEER DISCONNECTED", "2 Connected(made=true)"), sink.reports)
        assertTrue(driver.isConnected(PEER))
    }

    @Test
    fun gatt_driver_fails_connect_as_peer_forgot_bond_when_link_never_rose() {
        stack.bonded.add(PEER)
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.single()
        link.events.connected()
        serial.drain()

        link.events.disconnected(257)
        link.events.keyMissing()
        serial.drain()

        assertEquals(listOf("1 Failed(PEER_FORGOT_BOND)"), sink.reports)
    }

    @Test
    fun gatt_driver_fails_operation_and_runs_the_next_when_android_will_not_start_it() {
        val link = connected()
        link.refuses.add("write")

        driver.write(2u, PEER, byteArrayOf(0x01), withResponse = true)
        driver.discover(3u, PEER)
        serial.drain()

        assertEquals("2 Failed(OTHER)", sink.reports.last())
        assertEquals("discover", link.asked.last())
    }

    @Test
    fun gatt_driver_ignores_answer_when_it_is_for_no_running_operation() {
        val link = connected()

        driver.discover(2u, PEER)
        serial.drain()
        // A write's answer while discovery runs answers nothing.
        link.events.written(Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
    }

    @Test
    fun gatt_driver_fails_request_when_peer_has_no_link() {
        driver.discover(1u, PEER)
        driver.subscribe(2u, PEER)
        driver.write(3u, PEER, byteArrayOf(0x01), withResponse = true)
        serial.drain()

        assertEquals(listOf("1 Failed(DISCONNECTED)", "2 Failed(DISCONNECTED)", "3 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun gatt_driver_reports_notification_when_link_is_current() {
        val link = connected()

        link.events.notified(byteArrayOf(0x0A, 0x0B))
        serial.drain()

        assertEquals("notified $PEER 0a0b", sink.reports.last())
    }

    @Test
    fun gatt_driver_reports_drop_and_fails_waiting_requests_when_link_drops() {
        val link = connected()
        driver.write(2u, PEER, byteArrayOf(0x01), withResponse = true)
        driver.write(3u, PEER, byteArrayOf(0x02), withResponse = true)
        serial.drain()

        link.events.disconnected(8)
        serial.drain()

        // Each request is answered once: the one running and the one still queued.
        assertEquals(
            listOf("dropped $PEER DISCONNECTED", "2 Failed(DISCONNECTED)", "3 Failed(DISCONNECTED)"),
            sink.reports.drop(1),
        )
        assertFalse(driver.isConnected(PEER))
        assertEquals(23.toUShort(), driver.mtu(PEER))
        assertEquals("close", link.asked.last())
    }

    @Test
    fun gatt_driver_reports_drop_before_answering_when_connect_follows_a_drop() {
        val old = connected()
        sink.reports.clear()

        // Android's callback and the library's call race to the driver's thread.
        old.events.disconnected(19)
        driver.connect(2u, PEER)
        serial.drain()
        val next = stack.links.last()
        next.events.connected()
        next.events.mtu(185, Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED", "2 Connected(made=true)"), sink.reports)
    }

    @Test
    fun gatt_driver_ignores_callbacks_when_link_was_replaced() {
        val old = connected()
        driver.connect(2u, PEER)
        serial.drain()
        val next = stack.links.last()
        next.events.connected()
        next.events.mtu(185, Statuses.SUCCESS)
        serial.drain()
        sink.reports.clear()

        // The old `BluetoothGatt` still speaks: none of it is the new link's.
        old.events.notified(byteArrayOf(0x01))
        old.events.mtu(23, Statuses.SUCCESS)
        old.events.disconnected(22)
        serial.drain()

        assertTrue(sink.reports.isEmpty())
        assertTrue(driver.isConnected(PEER))
        assertEquals(185.toUShort(), driver.mtu(PEER))
        assertEquals(listOf("disconnect", "close"), old.asked.takeLast(2))
    }

    @Test
    fun gatt_driver_reports_nothing_more_when_link_is_closed() {
        val link = connected()
        driver.write(2u, PEER, byteArrayOf(0x01), withResponse = true)
        serial.drain()
        sink.reports.clear()

        driver.close(PEER, unsubscribe = false)
        serial.drain()

        // The request waiting on the link is answered, and the link's own end is not a drop.
        assertEquals(listOf("2 Failed(DISCONNECTED)"), sink.reports)
        assertFalse(driver.isConnected(PEER))
        link.events.notified(byteArrayOf(0x01))
        link.events.disconnected(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("2 Failed(DISCONNECTED)"), sink.reports)
        assertEquals(listOf("disconnect", "close"), link.asked.takeLast(2))
    }

    @Test
    fun gatt_driver_unsubscribes_before_disconnecting_when_close_asks() {
        val link = connected()
        driver.subscribe(2u, PEER)
        serial.drain()
        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        link.asked.clear()

        driver.close(PEER, unsubscribe = true)
        serial.drain()
        assertEquals(listOf("unsubscribe"), link.asked)

        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("unsubscribe", "disconnect"), link.asked)

        link.events.disconnected(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("unsubscribe", "disconnect", "close"), link.asked)
    }

    @Test
    fun gatt_driver_waits_for_write_in_flight_when_close_asks_to_unsubscribe() {
        val link = connected()
        driver.subscribe(2u, PEER)
        serial.drain()
        link.events.subscribed(Statuses.SUCCESS)
        driver.write(3u, PEER, byteArrayOf(0x01), withResponse = true)
        serial.drain()
        link.asked.clear()

        // Android refuses a second operation while it owes the write's answer.
        driver.close(PEER, unsubscribe = true)
        serial.drain()
        assertTrue(link.asked.isEmpty(), "asked ${link.asked} with the write in flight")
        assertEquals("3 Failed(DISCONNECTED)", sink.reports.last())

        link.events.written(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("unsubscribe"), link.asked)

        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("unsubscribe", "disconnect"), link.asked)
        // The waits that were answered do nothing when their time comes.
        serial.advance(GattDriver.STEP_WITHIN_MS)
        assertEquals(listOf("unsubscribe", "disconnect", "close"), link.asked)
    }

    @Test
    fun gatt_driver_unsubscribes_when_android_never_answers_the_write_in_flight() {
        val link = connected()
        driver.subscribe(2u, PEER)
        serial.drain()
        link.events.subscribed(Statuses.SUCCESS)
        driver.write(3u, PEER, byteArrayOf(0x01), withResponse = true)
        serial.drain()
        link.asked.clear()

        driver.close(PEER, unsubscribe = true)
        serial.drain()
        serial.advance(GattDriver.STEP_WITHIN_MS)
        assertEquals(listOf("unsubscribe"), link.asked)

        serial.advance(GattDriver.STEP_WITHIN_MS)
        assertEquals(listOf("unsubscribe", "disconnect"), link.asked)
    }

    @Test
    fun gatt_driver_lets_go_of_client_when_android_never_confirms_the_disconnect() {
        val link = connected()

        driver.close(PEER, unsubscribe = false)
        serial.drain()
        assertEquals("disconnect", link.asked.last())

        serial.advance(GattDriver.STEP_WITHIN_MS)

        assertEquals("close", link.asked.last())
        assertEquals(1, link.asked.count { it == "close" })
    }

    @Test
    fun gatt_driver_closes_link_and_fails_connect_when_abandoned() {
        driver.connect(1u, PEER)
        serial.drain()
        val link = stack.links.single()

        driver.abandon(PEER)
        serial.drain()

        assertEquals(listOf("1 Failed(DISCONNECTED)"), sink.reports)
        assertEquals(listOf("disconnect"), link.asked)
        // What Android says of the abandoned link answers nothing.
        link.events.connected()
        serial.drain()
        assertEquals(listOf("1 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun gatt_driver_does_nothing_when_closing_a_link_that_dropped() {
        val link = connected()
        link.events.disconnected(8)
        serial.drain()
        link.asked.clear()

        driver.close(PEER, unsubscribe = true)
        serial.drain()

        // The link is gone, so nothing is disconnected a second time.
        assertTrue(link.asked.isEmpty())
    }

    @Test
    fun gatt_driver_reports_only_bridges_when_scan_hears_devices() {
        driver.startScan(1u)
        serial.drain()
        val scan = stack.scan!!

        scan(Advert(PEER, "wartui", mapOf(0xFE10 to byteArrayOf(0x44, 0xC0.toByte()))))
        scan(Advert("02:00:5E:10:00:01", "headphones", mapOf(0x180F to byteArrayOf(0x64))))
        scan(Advert("02:00:5E:10:00:02", null, emptyMap()))
        serial.drain()

        assertEquals(listOf("1 Done", "heard $PEER id=44c0 name=wartui live=true"), sink.reports)
    }

    @Test
    fun gatt_driver_reports_nothing_when_scan_was_stopped() {
        driver.startScan(1u)
        serial.drain()
        val scan = stack.scan!!

        driver.stopScan()
        // An advertisement Android delivered as the scan stopped.
        scan(Advert(PEER, null, mapOf(0xFE10 to byteArrayOf(0x44, 0xC0.toByte()))))
        serial.drain()

        assertEquals(listOf("1 Done"), sink.reports)
        assertEquals(listOf("startScan", "stopScan"), stack.calls)
    }

    @Test
    fun gatt_driver_fails_scan_when_android_will_not_start_one() {
        stack.scanFailure = RadioError(RadioErrorKind.UNAUTHORIZED, "no")

        driver.startScan(1u)
        serial.drain()

        assertEquals(listOf("1 Failed(UNAUTHORIZED)"), sink.reports)
    }

    @Test
    fun gatt_driver_holds_scan_answer_when_android_may_still_refuse_the_scan() {
        driver.startScan(1u)
        serial.drain()
        assertTrue(sink.reports.isEmpty())

        serial.advance(GattDriver.SCAN_START_WITHIN_MS)

        assertEquals(listOf("1 Done"), sink.reports)
    }

    @Test
    fun gatt_driver_fails_scan_when_android_refuses_it_after_the_call() {
        driver.startScan(1u)
        serial.drain()

        // Android's sixth scan in 30 seconds: the call returned, and then this.
        stack.scanFailed!!(6)
        serial.drain()

        assertEquals(1, sink.reports.size)
        assertTrue(sink.reports.single().startsWith("1 Failed(OTHER)"), sink.reports.single())
        assertEquals(listOf("startScan", "stopScan"), stack.calls)
        // The wait for Android's word ends with nothing more to say.
        serial.advance(GattDriver.SCAN_START_WITHIN_MS)
        assertEquals(1, sink.reports.size)
    }

    @Test
    fun gatt_driver_stops_scan_and_reports_nothing_when_android_fails_it_once_answered() {
        driver.startScan(1u)
        serial.drain()
        serial.advance(GattDriver.SCAN_START_WITHIN_MS)
        val scan = stack.scan!!

        stack.scanFailed!!(3)
        scan(Advert(PEER, null, mapOf(0xFE10 to byteArrayOf(0x44, 0xC0.toByte()))))
        serial.drain()

        assertEquals(listOf("1 Done"), sink.reports)
        assertEquals("stopScan", stack.calls.last())
    }

    @Test
    fun gatt_driver_fails_only_the_new_scan_when_an_earlier_one_was_answered() {
        driver.startScan(1u)
        serial.drain()
        serial.advance(GattDriver.SCAN_START_WITHIN_MS)
        driver.startScan(2u)
        serial.drain()

        stack.scanFailed!!(6)
        serial.drain()

        assertEquals("1 Done", sink.reports.first())
        assertTrue(sink.reports.last().startsWith("2 Failed(OTHER)"), sink.reports.last())
        assertEquals(2, sink.reports.size)
    }

    @Test
    fun gatt_driver_lists_devices_without_ids_when_asked_what_android_knows() {
        stack.listed.add(Listed(PEER, "wartui"))
        stack.known.add(PEER)

        driver.known(1u)
        driver.recall(2u, PEER)
        driver.recall(3u, "02:00:5E:10:00:01")
        serial.drain()

        assertEquals(
            listOf("1 Known($PEER id=null name=wartui live=false)", "2 Recalled(true)", "3 Recalled(false)"),
            sink.reports,
        )
    }

    @Test
    fun gatt_driver_closes_every_link_and_stops_scan_when_shut_down() {
        val link = connected()
        driver.startScan(2u)
        driver.write(3u, PEER, byteArrayOf(0x01), withResponse = true)
        serial.drain()

        driver.shutdown()
        serial.drain()

        assertEquals("3 Failed(DISCONNECTED)", sink.reports.last())
        assertEquals("disconnect", link.asked.last())
        assertEquals("stopScan", stack.calls.last())
        assertFalse(driver.isConnected(PEER))
    }
}
