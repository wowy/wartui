package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.platform.permissions.SystemPrompts

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class UsbGateTest {
    @Mock private lateinit var host: UsbHost

    @Mock private lateinit var ports: PortsSink

    private val prompts = SystemPrompts()

    private val attached = MutableStateFlow(emptyList<UsbBridge>())

    private var linkIsUsb = false

    /** The gate with [plugged] on the port at launch. */
    private fun TestScope.gate(vararg plugged: UsbBridge): PlatformUsbGate {
        attached.value = plugged.toList()
        whenever(host.attached).thenReturn(attached)
        return PlatformUsbGate(host, ports, prompts, { linkIsUsb }, backgroundScope).also { runCurrent() }
    }

    private fun TestScope.plug(vararg plugged: UsbBridge) {
        attached.value = plugged.toList()
        runCurrent()
    }

    /** Android opens [bridge] as [fd], and Rust takes it. */
    private fun attaches(
        bridge: UsbBridge,
        fd: Int = FD,
    ) {
        whenever(host.open(bridge)).thenReturn(fd)
        whenever { ports.attach(fd) }.thenReturn(AttachResult.Attached)
    }

    /** The operator leaves Android's dialog for [bridge] up. */
    private fun leavesDialogUp(bridge: UsbBridge) {
        whenever { host.requestPermission(bridge) }.doSuspendableAnswer { awaitCancellation() }
    }

    /** Whether [connectUntried] left the device's `ConnectUsb` to its caller. */
    private suspend fun UsbGate.untried(id: Int): Boolean {
        var followed = false
        connectUntried(id) { followed = true }
        return followed
    }

    private fun plugged(
        granted: Boolean = false,
        refused: Boolean = false,
        asking: Boolean = false,
    ) = UsbState.Plugged(granted, refused, asking)

    @Test
    fun `usb gate attaches descriptor when bridge is granted`() =
        runTest {
            attaches(GRANTED)
            val gate = gate(GRANTED)
            assertEquals(plugged(granted = true), gate.state.value)

            assertTrue(gate.connect())
            runCurrent()

            assertEquals(UsbState.Attached, gate.state.value)
            verifyBlocking(host, never()) { requestPermission(any()) }
            verify(host, never()).release(any())
        }

    @Test
    fun `usb gate asks permission when bridge is not granted`() =
        runTest {
            val answer = CompletableDeferred<Boolean>()
            whenever { host.requestPermission(UNGRANTED) }.doSuspendableAnswer { answer.await() }
            attaches(UNGRANTED)
            val gate = gate(UNGRANTED)

            val connected = async { gate.connect() }
            runCurrent()
            assertEquals(plugged(asking = true), gate.state.value)
            answer.complete(true)

            assertTrue(connected.await())
            runCurrent()
            assertEquals(UsbState.Attached, gate.state.value)
        }

    @Test
    fun `usb gate attaches nothing when permission is refused`() =
        runTest {
            whenever { host.requestPermission(UNGRANTED) }.thenReturn(false)
            val gate = gate(UNGRANTED)

            assertFalse(gate.connect())
            runCurrent()

            assertEquals(plugged(refused = true), gate.state.value)
            verify(host, never()).open(any())
            verifyNoInteractions(ports)
        }

    @Test
    fun `usb gate asks again when permission was refused before`() =
        runTest {
            whenever { host.requestPermission(UNGRANTED) }.thenReturn(false, true)
            attaches(UNGRANTED)
            val gate = gate(UNGRANTED)
            assertFalse(gate.connect())

            assertTrue(gate.connect())
        }

    @Test
    fun `usb gate stops asking when bridge is unplugged during the dialog`() =
        runTest {
            leavesDialogUp(UNGRANTED)
            val gate = gate(UNGRANTED)
            val connected = async { gate.connect() }
            runCurrent()

            plug()

            assertFalse(connected.await())
            assertEquals(UsbState.Absent, gate.state.value)
            // The lost dialog holds no other prompt back.
            assertTrue(prompts.alone { true })
            verifyNoInteractions(ports)
        }

    @Test
    fun `usb gate takes a grant when it arrives with no answer`() =
        runTest {
            // The operator accepts Android's offer to open the app, which answers no dialog.
            leavesDialogUp(UNGRANTED)
            attaches(GRANTED)
            val gate = gate(UNGRANTED)
            val connected = async { gate.connect() }
            runCurrent()

            plug(GRANTED)

            assertTrue(connected.await())
            runCurrent()
            assertEquals(UsbState.Attached, gate.state.value)
        }

    @Test
    fun `usb gate does not ask when a permission request is up`() =
        runTest {
            whenever { host.requestPermission(UNGRANTED) }.thenReturn(true)
            attaches(UNGRANTED)
            val gate = gate(UNGRANTED)
            val answered = CompletableDeferred<Unit>()
            launch { prompts.alone { answered.await() } }
            runCurrent()

            val connected = async { gate.connect() }
            runCurrent()
            verifyBlocking(host, never()) { requestPermission(any()) }
            assertEquals(plugged(), gate.state.value)
            answered.complete(Unit)

            assertTrue(connected.await())
            verifyBlocking(host, times(1)) { requestPermission(UNGRANTED) }
        }

    @Test
    fun `usb gate gives up when bridge is unplugged before its turn to ask`() =
        runTest {
            val gate = gate(UNGRANTED)
            val answered = CompletableDeferred<Unit>()
            launch { prompts.alone { answered.await() } }
            runCurrent()
            val connected = async { gate.connect() }
            runCurrent()

            plug()

            // Before the other prompt is answered.
            assertFalse(connected.await())
            answered.complete(Unit)
            runCurrent()
            verifyBlocking(host, never()) { requestPermission(any()) }
        }

    @Test
    fun `usb gate does not ask when bridge is granted before its turn to ask`() =
        runTest {
            attaches(GRANTED)
            val gate = gate(UNGRANTED)
            val answered = CompletableDeferred<Unit>()
            launch { prompts.alone { answered.await() } }
            runCurrent()
            val connected = async { gate.connect() }
            runCurrent()

            plug(GRANTED)

            assertTrue(connected.await())
            answered.complete(Unit)
            runCurrent()
            verifyBlocking(host, never()) { requestPermission(any()) }
        }

    @Test
    fun `usb gate opens nothing when already attached`() =
        runTest {
            attaches(GRANTED)
            val gate = gate(GRANTED)
            gate.connect()

            assertTrue(gate.connect())

            verify(host, times(1)).open(any())
            verifyBlocking(ports, times(1)) { attach(any()) }
        }

    @Test
    fun `usb gate detaches and releases when bridge is unplugged`() =
        runTest {
            attaches(GRANTED)
            val gate = gate(GRANTED)
            gate.connect()

            plug()

            assertEquals(UsbState.Absent, gate.state.value)
            inOrder(ports, host) {
                verify(ports).detach()
                verify(host).release(GRANTED)
            }
        }

    @Test
    fun `usb gate detaches when bridge is unplugged during an attach`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
            val gate = gate(GRANTED)
            val connected = async { gate.connect() }
            runCurrent()

            plug()
            // The attach runs to its end first: the binding takes one call at a time.
            verify(ports, never()).detach()
            attaching.complete(AttachResult.Attached)

            assertFalse(connected.await())
            runCurrent()
            assertEquals(UsbState.Absent, gate.state.value)
            verify(ports, times(1)).detach()
            verify(host, times(1)).release(GRANTED)
        }

    @Test
    fun `usb gate lets an attach finish when its caller goes away`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
            val gate = gate(GRANTED)
            val caller = launch { gate.connect() }
            runCurrent()

            caller.cancel()
            attaching.complete(AttachResult.Attached)
            runCurrent()

            assertEquals(UsbState.Attached, gate.state.value)
        }

    @Test
    fun `usb gate reports several when two bridges are plugged`() =
        runTest {
            val gate = gate(GRANTED, OTHER)

            assertEquals(UsbState.Several, gate.state.value)
            assertFalse(gate.connect())
            verify(host, never()).open(any())
        }

    @Test
    fun `usb gate stays attached when a second bridge is plugged`() =
        runTest {
            attaches(GRANTED)
            linkIsUsb = true
            val gate = gate(GRANTED)
            gate.connect()

            plug(GRANTED, OTHER)
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(UsbState.Attached, gate.state.value)
            verify(ports, never()).detach()
            verify(host, times(1)).open(any())
        }

    @Test
    fun `usb gate does not take the second bridge when the attached one is unplugged`() =
        runTest {
            attaches(GRANTED)
            linkIsUsb = true
            val gate = gate(GRANTED, OTHER)
            plug(GRANTED)
            gate.connect()
            plug(GRANTED, OTHER)

            plug(OTHER)
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(plugged(granted = true), gate.state.value)
            verify(host, times(1)).open(any())
        }

    @Test
    fun `usb gate closes descriptor when ports refuse it and it is still the phones`() =
        runTest {
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.thenReturn(AttachResult.Refused(stillYours = true, detail = null))
            val gate = gate(GRANTED)

            assertFalse(gate.connect())
            runCurrent()

            assertEquals(UsbState.Failed(UsbFailure.NotABridgePort, null), gate.state.value)
            verify(host).close(FD)
        }

    @Test
    fun `usb gate closes nothing when rust already closed the descriptor`() =
        runTest {
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.thenReturn(AttachResult.Refused(stillYours = false, detail = "no serial number"))
            val gate = gate(GRANTED)

            assertFalse(gate.connect())
            runCurrent()

            assertEquals(UsbState.Failed(UsbFailure.DeviceRefused, "no serial number"), gate.state.value)
            verify(host, never()).close(any())
        }

    @Test
    fun `usb gate releases connection when ports refuse it`() =
        runTest {
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.thenReturn(AttachResult.Refused(stillYours = false, detail = null), AttachResult.Attached)
            val gate = gate(GRANTED)

            assertFalse(gate.connect())
            verify(host, times(1)).release(GRANTED)

            // A retry opens a connection of its own, and the failure goes with it.
            assertTrue(gate.connect())
            runCurrent()
            assertEquals(UsbState.Attached, gate.state.value)
            verify(host, times(1)).release(any())
        }

    @Test
    fun `usb gate reports could not open when host gives no descriptor`() =
        runTest {
            whenever(host.open(GRANTED)).thenReturn(null)
            val gate = gate(GRANTED)

            assertFalse(gate.connect())
            runCurrent()

            assertEquals(UsbState.Failed(UsbFailure.CouldNotOpen, null), gate.state.value)
            verifyNoInteractions(ports)
        }

    @Test
    fun `usb gate runs one connect when called twice at once`() =
        runTest {
            val answer = CompletableDeferred<Boolean>()
            whenever { host.requestPermission(UNGRANTED) }.doSuspendableAnswer { answer.await() }
            attaches(UNGRANTED)
            val gate = gate(UNGRANTED)

            val first = async { gate.connect() }
            val second = async { gate.connect() }
            runCurrent()
            answer.complete(true)

            assertTrue(first.await())
            assertTrue(second.await())
            verifyBlocking(host, times(1)) { requestPermission(any()) }
            verify(host, times(1)).open(any())
        }

    @Test
    fun `usb gate attaches a granted bridge when it was never tried`() =
        runTest {
            attaches(GRANTED)
            val gate = gate(GRANTED)

            assertTrue(gate.untried(GRANTED.id))
            runCurrent()

            assertEquals(UsbState.Attached, gate.state.value)
        }

    @Test
    fun `usb gate asks nothing when the untried bridge is not granted`() =
        runTest {
            val gate = gate(UNGRANTED)

            assertFalse(gate.untried(UNGRANTED.id))

            assertEquals(plugged(), gate.state.value)
            verifyBlocking(host, never()) { requestPermission(any()) }
            verify(host, never()).open(any())
        }

    @Test
    fun `usb gate leaves the untried bridge when another is beside it`() =
        runTest {
            val gate = gate(GRANTED, OTHER)

            assertFalse(gate.untried(GRANTED.id))

            verify(host, never()).open(any())
        }

    @Test
    fun `usb gate leaves a tried bridge to the operator when their connect attached it`() =
        runTest {
            attaches(GRANTED)
            val gate = gate(GRANTED)
            assertTrue(gate.connect())

            assertFalse(gate.untried(GRANTED.id))
        }

    @Test
    fun `usb gate leaves the link to the operator when their connect joins an attach`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
            val gate = gate(GRANTED)
            val untried = async { gate.untried(GRANTED.id) }
            runCurrent()
            val connected = async { gate.connect() }
            runCurrent()

            attaching.complete(AttachResult.Attached)

            assertTrue(connected.await())
            assertFalse(untried.await())
            verify(host, times(1)).open(any())
        }

    @Test
    fun `usb gate connects nothing when a bridge is plugged in at launch`() =
        runTest {
            linkIsUsb = true
            val gate = gate(GRANTED)
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(plugged(granted = true), gate.state.value)
            verify(host, never()).open(any())
        }

    @Test
    fun `usb gate connects again when bridge is replugged and link is usb`() =
        runTest {
            attaches(GRANTED)
            attaches(REPLUGGED, fd = FD + 1)
            attaches(REPLUGGED.copy(id = 4), fd = FD + 2)
            val gate = gate(GRANTED)
            gate.connect()
            linkIsUsb = true

            // Twice, since the first replug's connect must leave the watch on the cable running.
            for (again in listOf(REPLUGGED, REPLUGGED.copy(id = 4))) {
                plug()
                assertEquals(UsbState.Absent, gate.state.value)
                plug(again)
                assertEquals(UsbState.Attached, gate.state.value)
            }

            verify(ports, times(2)).detach()
            verify(host).release(GRANTED)
            verify(host).release(REPLUGGED)
        }

    /**
     * The gate over the plugs [PlugNumbers] gives, with one granted device whose id never changes.
     * [replug] takes it out and puts it back.
     */
    private fun TestScope.attachesAgain(replug: PlugNumbers.() -> Unit) {
        val numbers = PlugNumbers()

        whenever(host.open(any())).thenReturn(FD)
        whenever { ports.attach(FD) }.thenReturn(AttachResult.Attached)
        val gate = gate(*numbers.plugged(DEVICE_ID))
        backgroundScope.launch { gate.connect() }
        runCurrent()
        assertEquals(UsbState.Attached, gate.state.value)
        linkIsUsb = true

        for (time in 1..2) {
            numbers.replug()
            plug(*numbers.plugged(DEVICE_ID))

            assertEquals(UsbState.Attached, gate.state.value, "replug $time")
            verify(ports, times(time)).detach()
            verifyBlocking(ports, times(time + 1)) { attach(FD) }
        }
    }

    /** What the host reports once a reading lists [deviceIds], each granted. */
    private fun PlugNumbers.plugged(vararg deviceIds: Int): Array<UsbBridge> =
        read(deviceIds.toList()).values.map { UsbBridge(it, granted = true) }.toTypedArray()

    @Test
    fun `usb gate connects again when android reuses the replugged device's id`() =
        runTest {
            attachesAgain { plug(*plugged()) }
        }

    @Test
    fun `usb gate connects again when only the reported unplug tells a quick replug`() =
        runTest {
            attachesAgain { unplugged(DEVICE_ID) }
        }

    @Test
    fun `usb gate detaches before it attaches when unplug and replug arrive as one`() =
        runTest {
            attaches(GRANTED)
            attaches(REPLUGGED, fd = FD + 1)
            val gate = gate(GRANTED)
            gate.connect()
            linkIsUsb = true

            plug(REPLUGGED)

            assertEquals(UsbState.Attached, gate.state.value)
            inOrder(ports, host) {
                verifyBlocking(ports) { attach(FD) }
                verify(ports).detach()
                verify(host).release(GRANTED)
                verifyBlocking(ports) { attach(FD + 1) }
            }
        }

    @Test
    fun `usb gate connects the new plug when it comes during the last ones attach`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
            attaches(REPLUGGED, fd = FD + 1)
            linkIsUsb = true
            val gate = gate(GRANTED)
            val connected = async { gate.connect() }
            runCurrent()

            plug()
            plug(REPLUGGED)
            attaching.complete(AttachResult.Attached)

            // The first plug's connect answers for the first plug.
            assertFalse(connected.await())
            runCurrent()
            assertEquals(UsbState.Attached, gate.state.value)
            verify(ports, times(1)).detach()
            verify(host).release(GRANTED)
        }

    @Test
    fun `usb gate connects nothing when bridge is replugged and link is not usb`() =
        runTest {
            attaches(GRANTED)
            val gate = gate(GRANTED)
            gate.connect()

            plug()
            plug(REPLUGGED)
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(plugged(granted = true), gate.state.value)
            verify(host, times(1)).open(any())
        }

    /** The attached device was pulled while [OTHER] sat on the hub, and came back beside it. */
    private suspend fun TestScope.replugBesideAnother(): PlatformUsbGate {
        attaches(GRANTED)
        linkIsUsb = true
        val gate = gate(GRANTED)
        gate.connect()
        plug(GRANTED, OTHER)
        plug(OTHER)
        plug(OTHER, REPLUGGED)
        // Two plugged is the operator's to settle, however long they take.
        advanceTimeBy(60_000L)
        runCurrent()
        assertEquals(UsbState.Several, gate.state.value)
        verify(host, times(1)).open(any())
        return gate
    }

    @Test
    fun `usb gate attaches the replugged bridge when the other one is unplugged`() =
        runTest {
            attaches(REPLUGGED, fd = FD + 1)
            val gate = replugBesideAnother()

            plug(REPLUGGED)

            assertEquals(UsbState.Attached, gate.state.value)
            verify(host, times(1)).open(REPLUGGED)
        }

    @Test
    fun `usb gate leaves the replugged bridge when link is not usb once the other one is unplugged`() =
        runTest {
            val gate = replugBesideAnother()

            linkIsUsb = false
            plug(REPLUGGED)

            assertEquals(plugged(granted = true), gate.state.value)
            verify(host, never()).open(REPLUGGED)
        }

    @Test
    fun `usb gate leaves the replugged bridge when operator connected another one meanwhile`() =
        runTest {
            attaches(GRANTED)
            linkIsUsb = true
            val gate = gate(GRANTED)
            gate.connect()
            // The operator taps CONNECT for the other one, and the first comes back beside it
            // before they answer Android.
            val other = OTHER.copy(granted = false)
            plug(GRANTED, other)
            plug(other)
            val answer = CompletableDeferred<Boolean>()
            whenever { host.requestPermission(other) }.doSuspendableAnswer { answer.await() }
            attaches(other, fd = FD + 1)
            val connected = async { gate.connect() }
            runCurrent()
            plug(other, REPLUGGED)
            answer.complete(true)
            assertTrue(connected.await())
            runCurrent()

            plug(REPLUGGED)
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(plugged(granted = true), gate.state.value)
            verify(host, never()).open(REPLUGGED)
        }

    @Test
    fun `usb gate does not ask when a replugged bridge is granted within a second`() =
        runTest {
            val ungranted = REPLUGGED.copy(granted = false)
            attaches(REPLUGGED)
            linkIsUsb = true
            val gate = gate()

            plug(ungranted)
            advanceTimeBy(900L)
            runCurrent()
            assertEquals(plugged(), gate.state.value)
            plug(REPLUGGED)

            assertEquals(UsbState.Attached, gate.state.value)
            verifyBlocking(host, never()) { requestPermission(any()) }
        }

    @Test
    fun `usb gate asks when a replugged bridge is not granted after a second`() =
        runTest {
            val ungranted = REPLUGGED.copy(granted = false)
            leavesDialogUp(ungranted)
            linkIsUsb = true
            val gate = gate()

            plug(ungranted)
            verifyBlocking(host, never()) { requestPermission(any()) }
            advanceTimeBy(1_000L)
            runCurrent()

            assertEquals(plugged(asking = true), gate.state.value)
            // The dialog may be lost behind the app, and a replug is what brings it back.
            val again = ungranted.copy(id = 4)
            leavesDialogUp(again)
            plug()
            plug(again)
            advanceTimeBy(1_000L)
            runCurrent()
            verifyBlocking(host, times(1)) { requestPermission(again) }
        }

    @Test
    fun `usb gate asks once when operator refused before the replug wait ended`() =
        runTest {
            val ungranted = REPLUGGED.copy(granted = false)
            whenever { host.requestPermission(ungranted) }.thenReturn(false)
            linkIsUsb = true
            val gate = gate()
            plug(ungranted)

            // The operator taps CONNECT within the second, and refuses.
            assertFalse(gate.connect())
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(plugged(refused = true), gate.state.value)
            verifyBlocking(host, times(1)) { requestPermission(any()) }
        }

    /** A replug over a USB link, whose dialog the operator refuses while Android's offer stays up. */
    private fun TestScope.replugRefused(): PlatformUsbGate {
        val ungranted = REPLUGGED.copy(granted = false)
        whenever { host.requestPermission(ungranted) }.thenReturn(false)
        linkIsUsb = true
        val gate = gate()
        plug(ungranted)
        advanceTimeBy(1_000L)
        runCurrent()
        assertEquals(plugged(refused = true), gate.state.value)
        return gate
    }

    @Test
    fun `usb gate attaches a refused replug when android's offer grants it`() =
        runTest {
            attaches(REPLUGGED)
            val gate = replugRefused()

            plug(REPLUGGED)

            assertEquals(UsbState.Attached, gate.state.value)
            verifyBlocking(host, times(1)) { requestPermission(any()) }
        }

    @Test
    fun `usb gate attaches a replug that operator refused within the wait once it is granted`() =
        runTest {
            val ungranted = REPLUGGED.copy(granted = false)
            whenever { host.requestPermission(ungranted) }.thenReturn(false)
            attaches(REPLUGGED)
            linkIsUsb = true
            val gate = gate()
            plug(ungranted)
            assertFalse(gate.connect())
            advanceTimeBy(5_000L)
            runCurrent()

            plug(REPLUGGED)

            assertEquals(UsbState.Attached, gate.state.value)
            verifyBlocking(host, times(1)) { requestPermission(any()) }
        }

    @Test
    fun `usb gate leaves a refused replug when the link is no longer over usb at the grant`() =
        runTest {
            val gate = replugRefused()

            linkIsUsb = false
            plug(REPLUGGED)

            assertEquals(plugged(granted = true), gate.state.value)
            verify(host, never()).open(any())
        }

    @Test
    fun `usb gate stops watching a refused replug when it is unplugged`() =
        runTest {
            val gate = replugRefused()

            plug()
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(UsbState.Absent, gate.state.value)
            verify(host, never()).open(any())
        }

    @Test
    fun `usb gate attaches once when the grant comes while its dialog is up`() =
        runTest {
            val ungranted = REPLUGGED.copy(granted = false)
            leavesDialogUp(ungranted)
            attaches(REPLUGGED)
            linkIsUsb = true
            val gate = gate()
            plug(ungranted)
            advanceTimeBy(1_000L)
            runCurrent()
            assertEquals(plugged(asking = true), gate.state.value)

            plug(REPLUGGED)
            advanceTimeBy(5_000L)
            runCurrent()

            assertEquals(UsbState.Attached, gate.state.value)
            verify(host, times(1)).open(any())
        }

    @Test
    fun `usb gate attaches once when the grant comes during operator's connect after a refusal`() =
        runTest {
            attaches(REPLUGGED)
            val gate = replugRefused()
            leavesDialogUp(REPLUGGED.copy(granted = false))
            backgroundScope.launch { gate.connect() }
            runCurrent()
            assertEquals(plugged(asking = true), gate.state.value)

            plug(REPLUGGED)

            assertEquals(UsbState.Attached, gate.state.value)
            verify(host, times(1)).open(any())
        }

    @Test
    fun `usb gate clears the refusal when bridge reads granted`() =
        runTest {
            whenever { host.requestPermission(UNGRANTED) }.thenReturn(false)
            val gate = gate(UNGRANTED)
            assertFalse(gate.connect())
            runCurrent()
            assertEquals(plugged(refused = true), gate.state.value)

            plug(GRANTED)

            assertEquals(plugged(granted = true), gate.state.value)
        }

    @Test
    fun `usb gate attaches untried when operator's refusal was outgrown by a grant`() =
        runTest {
            whenever { host.requestPermission(UNGRANTED) }.thenReturn(false)
            attaches(GRANTED)
            val gate = gate(UNGRANTED)
            assertFalse(gate.connect())
            plug(GRANTED)

            assertTrue(gate.untried(GRANTED.id))
            runCurrent()

            assertEquals(UsbState.Attached, gate.state.value)
        }

    @Test
    fun `usb gate leaves untried to the operator when their attach failed`() =
        runTest {
            whenever(host.open(GRANTED)).thenReturn(null)
            val gate = gate(GRANTED)
            assertFalse(gate.connect())

            assertFalse(gate.untried(GRANTED.id))

            verify(host, times(1)).open(any())
        }

    @Test
    fun `usb gate leaves untried to the operator when they chose another link during the attach`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
            val gate = gate(GRANTED)
            val untried = async { gate.untried(GRANTED.id) }
            runCurrent()

            gate.otherLinkChosen()
            attaching.complete(AttachResult.Attached)

            assertFalse(untried.await())
            runCurrent()
            assertEquals(UsbState.Attached, gate.state.value)
        }

    private companion object {
        const val FD = 41

        /** Android's id for a device, which a replug may keep. */
        const val DEVICE_ID = 1002

        val UNGRANTED = UsbBridge(id = 1, granted = false)
        val GRANTED = UsbBridge(id = 1, granted = true)
        val OTHER = UsbBridge(id = 2, granted = true)

        /** The first device plugged in again: a plug of its own, and the grant kept. */
        val REPLUGGED = UsbBridge(id = 3, granted = true)
    }
}
