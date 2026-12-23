package racing.deadbear.wartui.gatt

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.core.RadioError
import racing.deadbear.wartui.core.RadioErrorKind

/** The adapter contract of `crates/wartui-ffi/README.md`, against a scripted Android. */
class GattDriverTest {
    private val stack = FakeStack()
    private val serial = ManualSerial()
    private val sink = RecordingSink()
    private val driver = GattDriver(stack, serial, UUIDS).also { it.attach(sink) }

    /** A link to [PEER] that is up at [mtu], its connect answered as request 1. */
    private fun connected(mtu: Int = 185): FakeLink {
        driver.connect(1u, PEER, mayPair = true)
        serial.drain()
        val link = stack.links.last()
        link.events.connected()
        link.events.mtu(mtu, Statuses.SUCCESS)
        serial.drain()
        return link
    }

    @Test
    fun `gatt driver does nothing before returning when called`() {
        driver.connect(1u, PEER, mayPair = true)

        // The call only queued its work: Android is asked on the driver's queue.
        assertTrue(stack.links.isEmpty())
        assertTrue(sink.reports.isEmpty())
    }

    @Test
    fun `gatt driver asks for mtu before answering when link connects`() {
        driver.connect(1u, PEER, mayPair = true)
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
    fun `gatt driver keeps minimum mtu when android refuses the request`() {
        driver.connect(1u, PEER, mayPair = true)
        serial.drain()
        val link = stack.links.single()
        link.refuses.add("mtu")
        link.events.connected()
        serial.drain()

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
        assertEquals(23.toUShort(), driver.mtu(PEER))
    }

    @Test
    fun `gatt driver keeps minimum mtu when android fails the request and link stays`() {
        driver.connect(1u, PEER, mayPair = true)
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
    fun `gatt driver fails connect as peer forgot bond when mtu request fails and link ends`() {
        stack.bonded.add(PEER)
        driver.connect(1u, PEER, mayPair = true)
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
    fun `gatt driver reads minimum mtu when peer has no link`() {
        assertEquals(23.toUShort(), driver.mtu(PEER))
        assertFalse(driver.isConnected(PEER))
    }

    @Test
    fun `gatt driver says link was found when android already held one`() {
        stack.linked.add(PEER)

        connected()

        assertEquals(listOf("1 Connected(made=false)"), sink.reports)
    }

    @Test
    fun `gatt driver fails connect when link never comes up`() {
        driver.connect(1u, PEER, mayPair = true)
        serial.drain()
        val link = stack.links.single()

        link.events.disconnected(133)
        serial.drain()

        // A failed connect is the request's failure, not a drop: no link was reported up.
        assertEquals(listOf("1 Failed(DISCONNECTED)"), sink.reports)
        assertEquals(listOf("close"), link.asked)
    }

    @Test
    fun `gatt driver fails connect when android has no such device`() {
        stack.absent.add(PEER)

        driver.connect(1u, PEER, mayPair = true)
        serial.drain()

        assertEquals(listOf("1 Failed(OTHER)"), sink.reports)
    }

    @Test
    fun `gatt connect fails as no bond when it may not pair and phone holds no bond`() {
        driver.connect(1u, PEER, mayPair = false)
        serial.drain()

        // Android would pair on the connect, so it is never asked to make one.
        assertEquals(listOf("1 Failed(NO_BOND)"), sink.reports)
        assertTrue(stack.links.isEmpty())
    }

    @Test
    fun `gatt connect connects when it may not pair and phone holds the bond`() {
        stack.bonded.add(PEER)

        driver.connect(1u, PEER, mayPair = false)
        serial.drain()
        val link = stack.links.single()
        link.events.connected()
        link.events.mtu(185, Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
    }

    @Test
    fun `gatt connect connects when it may pair and phone holds no bond`() {
        driver.connect(1u, PEER, mayPair = true)
        serial.drain()
        val link = stack.links.single()
        link.events.connected()
        link.events.mtu(185, Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
    }

    @Test
    fun `gatt driver fails request when bluetooth is unusable`() {
        stack.unusable = RadioError(RadioErrorKind.POWERED_OFF, "off")

        driver.recall(1u, PEER)
        driver.known(2u)
        driver.startScan(3u)
        driver.connect(4u, PEER, mayPair = true)
        serial.drain()

        assertEquals(
            listOf("1 Failed(POWERED_OFF)", "2 Failed(POWERED_OFF)", "3 Failed(POWERED_OFF)", "4 Failed(POWERED_OFF)"),
            sink.reports,
        )
        assertTrue(stack.links.isEmpty())
    }

    @Test
    fun `gatt driver runs one operation at a time when several are asked`() {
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
    fun `gatt driver answers no service when discovery finds none`() {
        val link = connected()
        link.finds = false

        driver.discover(2u, PEER)
        serial.drain()
        link.events.discovered(Statuses.SUCCESS)
        serial.drain()

        assertEquals("2 Failed(NO_SERVICE)", sink.reports.last())
    }

    @Test
    fun `gatt driver answers not bonded when peer refuses subscription for authentication`() {
        val link = connected()

        driver.subscribe(2u, PEER)
        serial.drain()
        link.events.subscribed(5)
        serial.drain()

        assertEquals("2 Failed(NOT_BONDED)", sink.reports.last())
    }

    @Test
    fun `gatt driver answers peer forgot bond when android reports key missing`() {
        val link = connected()

        driver.subscribe(2u, PEER)
        serial.drain()
        link.events.keyMissing()
        link.events.disconnected(22)
        serial.drain()

        assertEquals(listOf("dropped $PEER PEER_FORGOT_BOND", "2 Failed(PEER_FORGOT_BOND)"), sink.reports.drop(1))
    }

    @Test
    fun `gatt driver answers peer forgot bond when android says so after the drop`() {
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
    fun `gatt driver fails request with the drops error when it arrives after the drop`() {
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
    fun `gatt driver forgets why a link dropped when peer is connected again`() {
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
    fun `gatt driver reports plain drop when android says nothing of a bonded peers bond`() {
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
    fun `gatt driver reports plain drop at once when bonded peers link ends with no reason as it subscribes`() {
        stack.bonded.add(PEER)
        val link = connected()
        driver.subscribe(2u, PEER)
        serial.drain()
        sink.reports.clear()

        // A phone that held the bond at connect does not pair as it subscribes.
        link.events.disconnected(Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED", "2 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun `gatt driver reports drop before answering when connect follows a bonded peers drop`() {
        stack.bonded.add(PEER)
        val old = connected()
        sink.reports.clear()

        old.events.disconnected(257)
        driver.connect(2u, PEER, mayPair = true)
        serial.drain()
        val next = stack.links.last()
        next.events.connected()
        next.events.mtu(185, Statuses.SUCCESS)
        serial.advance(GattDriver.BOND_WORD_WITHIN_MS)

        // The connect ends the wait, and the wait's own end says nothing of the new link.
        assertEquals(listOf("dropped $PEER DISCONNECTED", "2 Connected(made=true)"), sink.reports)
        assertTrue(driver.isConnected(PEER))
    }

    /** A link to [PEER], which this phone holds no bond for, with its subscription asked as request 3. */
    private fun subscribing(): FakeLink {
        val link = connected()
        driver.discover(2u, PEER)
        serial.drain()
        link.events.discovered(Statuses.SUCCESS)
        driver.subscribe(3u, PEER)
        serial.drain()
        sink.reports.clear()
        return link
    }

    @Test
    fun `gatt driver fails subscription as pairing failed when unbonded link ends as it subscribes`() {
        val link = subscribing()

        // A Galaxy S20 FE on Android 13, against a device outside its pairing window: Android
        // pairs, the device ends the link, and Android says nothing of the pairing.
        link.events.disconnected(Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("dropped $PEER PAIRING_FAILED", "3 Failed(PAIRING_FAILED)"), sink.reports)
        assertFalse(driver.isConnected(PEER))
        assertEquals("close", link.asked.last())
    }

    @Test
    fun `gatt driver fails subscription as pairing failed when android 17 ends unbonded link as it subscribes`() {
        val link = subscribing()

        // A Pixel 8 on Android 17, against a device outside its pairing window.
        link.events.pairing()
        link.events.disconnected(257)
        serial.drain()

        assertEquals(listOf("dropped $PEER PAIRING_FAILED", "3 Failed(PAIRING_FAILED)"), sink.reports)

        // Android's word after the end changes nothing: the end is reported once.
        link.events.pairingFailed()
        serial.drain()
        assertEquals(2, sink.reports.size)
    }

    @Test
    fun `gatt driver fails subscription as pairing failed when bond falls to none before link ends`() {
        val link = subscribing()

        // Android pairs as notifications are turned on, says the pairing failed, and the device
        // ends the link.
        link.events.pairing()
        link.events.pairingFailed()
        link.events.disconnected(257)
        serial.drain()

        assertEquals(listOf("dropped $PEER PAIRING_FAILED", "3 Failed(PAIRING_FAILED)"), sink.reports)
    }

    @Test
    fun `gatt driver reports plain drop at once when unbonded link ends with no subscription asked`() {
        val link = connected()
        driver.discover(2u, PEER)
        serial.drain()
        sink.reports.clear()

        // Android pairs as the phone subscribes, so an end before that is not a pairing's.
        link.events.disconnected(19)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED", "2 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun `gatt driver reports plain drop when unbonded link ends as it subscribes after a pairing made the bond`() {
        val link = subscribing()
        stack.bonded.add(PEER)

        link.events.disconnected(Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED", "3 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun `gatt driver fails request plainly when a pairing fails that the link never saw begin`() {
        val link = subscribing()

        // An earlier try's pairing, which began before this link was made, falls to none.
        link.events.pairingFailed()
        link.events.subscribed(137)
        serial.drain()

        assertEquals(listOf("3 Failed(OTHER)"), sink.reports)
        assertTrue(driver.isConnected(PEER))
    }

    @Test
    fun `gatt driver reports plain drop when unbonded link times out as it pairs`() {
        val link = subscribing()

        link.events.pairing()
        link.events.pairingFailed()
        link.events.disconnected(8)
        serial.drain()

        // A timeout is range, by Android's account, and waits for nothing.
        assertEquals(listOf("dropped $PEER DISCONNECTED", "3 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun `gatt driver reports drop at once when unbonded link times out before android says anything`() {
        subscribing().events.disconnected(147)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED", "3 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun `gatt driver ignores failed pairing when phone held the bond at connect`() {
        stack.bonded.add(PEER)
        val link = connected()
        driver.subscribe(2u, PEER)
        serial.drain()
        sink.reports.clear()

        link.events.pairing()
        link.events.pairingFailed()
        link.events.disconnected(257)
        link.events.pairing()
        link.events.pairingFailed()
        serial.drain()
        assertTrue(sink.reports.isEmpty())
        serial.advance(GattDriver.BOND_WORD_WITHIN_MS)

        assertEquals(listOf("dropped $PEER DISCONNECTED", "2 Failed(DISCONNECTED)"), sink.reports)
    }

    /** Android's bond state for this link's pairing rises to bonding and falls to none. */
    private fun FakeLink.pairingFalls() {
        events.pairing()
        events.pairingFailed()
        serial.drain()
    }

    @Test
    fun `gatt driver fails subscription as not accepted when bond falls to none and link stays`() {
        val link = subscribing()

        // The operator taps Cancel on Android's request: the link stays, and nothing answers.
        link.pairingFalls()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS - 1)
        assertTrue(sink.reports.isEmpty(), "${sink.reports}")

        serial.advance(1)
        assertEquals(listOf("3 Failed(PAIRING_NOT_ACCEPTED)"), sink.reports)
        assertTrue(driver.isConnected(PEER))

        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertEquals(1, sink.reports.size)

        // The end that follows is reported, and answers nothing twice.
        link.events.disconnected(19)
        serial.drain()
        assertEquals(2, sink.reports.size)
        assertTrue(sink.reports.last().startsWith("dropped $PEER "), sink.reports.last())
    }

    @Test
    fun `gatt driver runs the next operation when subscription was not accepted`() {
        val link = subscribing()
        driver.write(4u, PEER, byteArrayOf(1), withResponse = true)
        link.pairingFalls()
        assertEquals("subscribe", link.asked.last())

        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)

        assertEquals("write 01 request", link.asked.last())
    }

    @Test
    fun `gatt driver fails subscription as pairing failed when link ends soon after bond falls to none`() {
        // A device outside its pairing window. Android 17 gives 257 for its end, and 13 gives 0.
        listOf(257, Statuses.SUCCESS).forEach { status ->
            val link = subscribing()
            link.pairingFalls()
            serial.advance(GattDriver.DECLINE_END_WITHIN_MS - 1)

            link.events.disconnected(status)
            serial.drain()
            val expected = listOf("dropped $PEER PAIRING_FAILED", "3 Failed(PAIRING_FAILED)")
            assertEquals(expected, sink.reports, "$status")

            serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
            assertEquals(expected, sink.reports, "$status")
        }
    }

    @Test
    fun `gatt driver reports plain drop when link times out soon after bond falls to none`() {
        val link = subscribing()
        link.pairingFalls()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS - 1)

        link.events.disconnected(8)
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)

        assertEquals(listOf("dropped $PEER DISCONNECTED", "3 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun `gatt driver fails subscription as not accepted when it fails after the pairing did and link stays`() {
        val link = subscribing()

        link.pairingFalls()
        link.events.subscribed(137)
        serial.drain()
        // Android may say only next that the link ended, so the failure is held.
        assertTrue(sink.reports.isEmpty(), "${sink.reports}")

        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertEquals(listOf("3 Failed(PAIRING_NOT_ACCEPTED)"), sink.reports)
        assertTrue(driver.isConnected(PEER))
    }

    @Test
    fun `gatt driver fails subscription as pairing failed when it fails after the pairing did and link ends`() {
        val link = subscribing()

        link.pairingFalls()
        link.events.subscribed(137)
        link.events.disconnected(257)
        serial.drain()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)

        assertEquals(listOf("dropped $PEER PAIRING_FAILED", "3 Failed(PAIRING_FAILED)"), sink.reports)
    }

    @Test
    fun `gatt driver answers subscription when android pairs again and bonds`() {
        val link = subscribing()
        link.pairingFalls()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS - 1)

        // The old wait would run out while Android still pairs, with no bond made yet.
        link.events.pairing()
        serial.drain()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertTrue(sink.reports.isEmpty(), "${sink.reports}")

        stack.bonded.add(PEER)
        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertEquals(listOf("3 Done"), sink.reports)
    }

    @Test
    fun `gatt driver waits in full again when a second pairing falls to none`() {
        val link = subscribing()
        link.pairingFalls()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS - 1)

        link.pairingFalls()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS - 1)
        assertTrue(sink.reports.isEmpty(), "${sink.reports}")

        serial.advance(1)
        assertEquals(listOf("3 Failed(PAIRING_NOT_ACCEPTED)"), sink.reports)
    }

    @Test
    fun `gatt driver answers held failure at once when android pairs again`() {
        val link = subscribing()
        link.pairingFalls()
        link.events.subscribed(137)
        serial.drain()

        // Android answered the subscription already, so nothing else will.
        link.events.pairing()
        serial.drain()
        assertEquals(listOf("3 Failed(PAIRING_FAILED)"), sink.reports)

        link.events.pairingFailed()
        serial.drain()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertEquals(1, sink.reports.size)
        assertTrue(driver.isConnected(PEER))
    }

    @Test
    fun `gatt driver leaves subscription waiting when bond is made after bond falls to none`() {
        val link = subscribing()
        link.pairingFalls()
        stack.bonded.add(PEER)

        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertTrue(sink.reports.isEmpty(), "${sink.reports}")

        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("3 Done"), sink.reports)
    }

    @Test
    fun `gatt driver fails held subscription plainly when bond is made before the wait ends`() {
        val link = subscribing()
        link.pairingFalls()
        link.events.subscribed(133)
        serial.drain()
        stack.bonded.add(PEER)

        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)

        assertEquals(listOf("3 Failed(OTHER)"), sink.reports)
    }

    @Test
    fun `gatt driver reports nothing when bond falls to none that the link never saw begin`() {
        val link = subscribing()

        link.events.pairingFailed()
        serial.drain()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)

        assertTrue(sink.reports.isEmpty(), "${sink.reports}")
    }

    @Test
    fun `gatt driver reports nothing when bond held at connect falls to none and link stays`() {
        stack.bonded.add(PEER)
        val link = subscribing()

        stack.bonded.remove(PEER)
        link.pairingFalls()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)

        assertTrue(sink.reports.isEmpty(), "${sink.reports}")
    }

    @Test
    fun `gatt driver reports nothing when bond falls to none with no subscription waiting`() {
        val link = connected()
        sink.reports.clear()
        link.pairingFalls()

        // Asked after the fall, so the fall starts no wait for it.
        driver.subscribe(3u, PEER)
        serial.drain()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertTrue(sink.reports.isEmpty(), "${sink.reports}")

        link.events.subscribed(Statuses.SUCCESS)
        link.pairingFalls()
        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertEquals(listOf("3 Done"), sink.reports)
    }

    @Test
    fun `gatt driver answers subscription once when link is closed soon after bond falls to none`() {
        val link = subscribing()
        link.pairingFalls()

        driver.close(PEER, unsubscribe = true)
        serial.drain()
        assertEquals(listOf("3 Failed(DISCONNECTED)"), sink.reports)

        serial.advance(GattDriver.DECLINE_END_WITHIN_MS)
        assertEquals(1, sink.reports.size)
        assertFalse(driver.isConnected(PEER))
    }

    @Test
    fun `gatt driver reports plain drop when a later pairing made the bond`() {
        val link = subscribing()

        // The first pairing fell to none, and Android paired again on the same link.
        link.events.pairing()
        link.events.pairingFailed()
        serial.drain()
        stack.bonded.add(PEER)
        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        assertEquals(listOf("3 Done"), sink.reports)

        link.events.disconnected(19)
        serial.drain()
        // A bonded peer's end waits on Android's word about the bond.
        serial.advance(GattDriver.BOND_WORD_WITHIN_MS)

        assertEquals(listOf("3 Done", "dropped $PEER DISCONNECTED"), sink.reports)
    }

    @Test
    fun `gatt driver fails request plainly when a later pairing made the bond`() {
        val link = subscribing()
        link.events.pairing()
        link.events.pairingFailed()
        serial.drain()
        stack.bonded.add(PEER)

        link.events.subscribed(133)
        serial.drain()

        assertEquals(listOf("3 Failed(OTHER)"), sink.reports)
    }

    @Test
    fun `gatt driver reports drop at once when unbonded link ends after subscribing`() {
        val link = subscribing()
        link.events.subscribed(Statuses.SUCCESS)
        serial.drain()
        sink.reports.clear()

        // The subscription that starts the pairing succeeded, so the end is not the pairing's.
        link.events.disconnected(19)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED"), sink.reports)
    }

    @Test
    fun `gatt driver fails connect as peer forgot bond when link never rose`() {
        stack.bonded.add(PEER)
        driver.connect(1u, PEER, mayPair = true)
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
    fun `gatt driver fails operation and runs the next when android will not start it`() {
        val link = connected()
        link.refuses.add("write")

        driver.write(2u, PEER, byteArrayOf(0x01), withResponse = true)
        driver.discover(3u, PEER)
        serial.drain()

        assertEquals("2 Failed(OTHER)", sink.reports.last())
        assertEquals("discover", link.asked.last())
    }

    @Test
    fun `gatt driver ignores answer when it is for no running operation`() {
        val link = connected()

        driver.discover(2u, PEER)
        serial.drain()
        // A write's answer while discovery runs answers nothing.
        link.events.written(Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("1 Connected(made=true)"), sink.reports)
    }

    @Test
    fun `gatt driver fails request when peer has no link`() {
        driver.discover(1u, PEER)
        driver.subscribe(2u, PEER)
        driver.write(3u, PEER, byteArrayOf(0x01), withResponse = true)
        serial.drain()

        assertEquals(listOf("1 Failed(DISCONNECTED)", "2 Failed(DISCONNECTED)", "3 Failed(DISCONNECTED)"), sink.reports)
    }

    @Test
    fun `gatt driver reports notification when link is current`() {
        val link = connected()

        link.events.notified(byteArrayOf(0x0A, 0x0B))
        serial.drain()

        assertEquals("notified $PEER 0a0b", sink.reports.last())
    }

    @Test
    fun `gatt driver reports drop and fails waiting requests when link drops`() {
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
    fun `gatt driver reports drop before answering when connect follows a drop`() {
        val old = connected()
        sink.reports.clear()

        // Android's callback and the library's call race to the driver's queue.
        old.events.disconnected(19)
        driver.connect(2u, PEER, mayPair = true)
        serial.drain()
        val next = stack.links.last()
        next.events.connected()
        next.events.mtu(185, Statuses.SUCCESS)
        serial.drain()

        assertEquals(listOf("dropped $PEER DISCONNECTED", "2 Connected(made=true)"), sink.reports)
    }

    @Test
    fun `gatt driver ignores callbacks when link was replaced`() {
        val old = connected()
        driver.connect(2u, PEER, mayPair = true)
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
    fun `gatt driver reports nothing more when link is closed`() {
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
    fun `gatt driver unsubscribes before disconnecting when close asks`() {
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
    fun `gatt driver waits for write in flight when close asks to unsubscribe`() {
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
    fun `gatt driver unsubscribes when android never answers the write in flight`() {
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
    fun `gatt driver lets go of client when android never confirms the disconnect`() {
        val link = connected()

        driver.close(PEER, unsubscribe = false)
        serial.drain()
        assertEquals("disconnect", link.asked.last())

        serial.advance(GattDriver.STEP_WITHIN_MS)

        assertEquals("close", link.asked.last())
        assertEquals(1, link.asked.count { it == "close" })
    }

    @Test
    fun `gatt driver closes link and fails connect when abandoned`() {
        driver.connect(1u, PEER, mayPair = true)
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
    fun `gatt driver does nothing when closing a link that dropped`() {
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
    fun `gatt driver reports only bridges when scan hears devices`() {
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
    fun `gatt driver reports nothing when scan was stopped`() {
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
    fun `gatt driver fails scan when android will not start one`() {
        stack.scanFailure = RadioError(RadioErrorKind.UNAUTHORIZED, "no")

        driver.startScan(1u)
        serial.drain()

        assertEquals(listOf("1 Failed(UNAUTHORIZED)"), sink.reports)
    }

    @Test
    fun `gatt driver holds scan answer when android may still refuse the scan`() {
        driver.startScan(1u)
        serial.drain()
        assertTrue(sink.reports.isEmpty())

        serial.advance(GattDriver.SCAN_START_WITHIN_MS)

        assertEquals(listOf("1 Done"), sink.reports)
    }

    @Test
    fun `gatt driver fails scan when android refuses it after the call`() {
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
    fun `gatt driver stops scan and reports nothing when android fails it once answered`() {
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
    fun `gatt driver fails only the new scan when an earlier one was answered`() {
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
    fun `gatt driver lists devices without ids when asked what android knows`() {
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
    fun `gatt driver closes every link and stops scan when shut down`() {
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
