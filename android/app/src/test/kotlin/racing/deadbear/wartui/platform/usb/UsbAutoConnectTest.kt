package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.EnumSource
import org.junit.jupiter.params.provider.MethodSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.mock
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.connectModel
import racing.deadbear.wartui.appcore.deviceModel
import racing.deadbear.wartui.appcore.problem
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Notice
import racing.deadbear.wartui.core.Remedy
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.SkippedMessages
import racing.deadbear.wartui.platform.permissions.SystemPrompts
import racing.deadbear.wartui.ui.device.DeviceViewModel

/** Over the real gate, since which of the two connects a plug is what these tests are about. */
@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class UsbAutoConnectTest {
    @Mock private lateinit var host: UsbHost

    @Mock private lateinit var ports: PortsSink

    @Mock private lateinit var core: AppCore

    /** Read wherever a test taps FIND DEVICES or a device, which not every test does. */
    @Mock(strictness = Mock.Strictness.LENIENT)
    private lateinit var skipped: SkippedMessages

    private val attached = MutableStateFlow(emptyList<UsbBridge>())

    private val models = MutableStateFlow(NO_DEVICE)

    /** What the gate reads of the link. The app reads the model's, which a test may have it read late. */
    private var linkIsUsb = { models.value.link.kind == LinkOver.USB }

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(StandardTestDispatcher())
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    /** The app started with [plugged] on the port and the core at [model]. */
    private fun TestScope.launched(
        vararg plugged: UsbBridge,
        model: AppModel = NO_DEVICE,
    ): UsbGate {
        attached.value = plugged.toList()
        models.value = model
        return gate().also { follow(it) }
    }

    private fun TestScope.gate(): UsbGate {
        whenever(host.attached).thenReturn(attached)
        return PlatformUsbGate(host, ports, SystemPrompts(), { linkIsUsb() }, backgroundScope).also { settle() }
    }

    private fun TestScope.follow(gate: UsbGate) {
        whenever(core.models).thenReturn(models)
        UsbAutoConnect(host, gate, core, backgroundScope)
        settle()
    }

    private fun TestScope.plug(vararg plugged: UsbBridge) {
        attached.value = plugged.toList()
        settle()
    }

    private fun TestScope.reads(model: AppModel) {
        models.value = model
        settle()
    }

    /** Past the gate's wait for a replug's grant. */
    private fun TestScope.settle() {
        runCurrent()
        advanceTimeBy(5_000L)
        runCurrent()
    }

    /** Android opens every device, and Rust takes it. */
    private fun attaches() {
        whenever(host.open(any())).thenReturn(FD)
        whenever { ports.attach(FD) }.thenReturn(AttachResult.Attached)
    }

    private fun sent(count: Int) = verify(core, times(count)).send(WartuiIntent.Device(DeviceIntent.ConnectUsb))

    private fun attachedTimes(count: Int) = verifyBlocking(ports, times(count)) { attach(any()) }

    private fun asksNothing() = verifyBlocking(host, never()) { requestPermission(any()) }

    @Test
    fun `usb auto connect connects at launch when device is granted`() =
        runTest {
            attaches()

            launched(GRANTED)

            sent(1)
            asksNothing()
        }

    @Test
    fun `usb auto connect connects when a granted device is plugged in`() =
        runTest {
            attaches()
            launched()
            sent(0)

            plug(GRANTED)

            sent(1)
        }

    @Test
    fun `usb auto connect asks nothing and sends nothing when device is not granted`() =
        runTest {
            launched(UNGRANTED)

            attachedTimes(0)
            sent(0)
            asksNothing()
        }

    @Test
    fun `usb auto connect connects when the grant arrives later`() =
        runTest {
            attaches()
            launched(UNGRANTED)

            plug(GRANTED)

            sent(1)
            asksNothing()
        }

    @Test
    fun `usb auto connect replaces the connect when one is being made over bluetooth`() =
        runTest {
            attaches()

            launched(GRANTED, model = model(Stage.CONNECTING, LinkOver.BLUETOOTH))

            sent(1)
        }

    @Test
    fun `usb auto connect does nothing when a connect is being made over usb`() =
        runTest {
            launched(GRANTED, model = model(Stage.CONNECTING, LinkOver.USB))

            // Failed, the plug is still acted on.
            reads(NO_DEVICE)
            plug(GRANTED.copy(granted = false))
            plug(GRANTED)

            attachedTimes(0)
            sent(0)
        }

    @Test
    fun `usb auto connect leaves a connected device and its plug when a granted one is plugged in`() =
        runTest {
            launched()
            val connected = Stage.entries - Stage.NO_BRIDGE - Stage.CONNECTING

            for ((plug, stage) in connected.withIndex()) {
                val bridge = UsbBridge(id = 10 + plug, granted = true)
                reads(model(stage, LinkOver.BLUETOOTH))
                plug(bridge)
                // The operator disconnects, and the port changes once more around the same plug.
                reads(NO_DEVICE)
                plug(bridge, OTHER)
                plug(bridge)
                plug()
            }

            attachedTimes(0)
            sent(0)
        }

    @Test
    fun `usb auto connect leaves the same plug when operator disconnected or it failed`() =
        runTest {
            attaches()
            launched(GRANTED)
            reads(model(Stage.IDLE, LinkOver.USB))

            reads(NO_DEVICE)
            plug(GRANTED, OTHER)
            plug(GRANTED)

            sent(1)
        }

    @Test
    fun `usb auto connect sends nothing and does not try again when attach fails`() =
        runTest {
            whenever(host.open(GRANTED)).thenReturn(null)
            launched(GRANTED)

            plug(GRANTED, OTHER)
            plug(GRANTED)

            verify(host, times(1)).open(any())
            sent(0)
        }

    @Test
    fun `usb auto connect connects again when device is replugged with none connected`() =
        runTest {
            attaches()
            launched(GRANTED)
            reads(model(Stage.IDLE, LinkOver.USB))
            reads(NO_DEVICE)

            plug()
            plug(REPLUGGED)

            attachedTimes(2)
            sent(2)
        }

    @Test
    fun `usb auto connect connects when gate attached the replug for a link that had ended`() =
        runTest {
            attaches()
            // The gate read the link just before its end reached the model, and got there first.
            linkIsUsb = { true }
            val gate = gate()
            plug(REPLUGGED)
            attachedTimes(1)

            follow(gate)

            attachedTimes(1)
            sent(1)
        }

    @Test
    fun `usb auto connect leaves the replug to the gate when a capture runs over usb`() =
        runTest {
            attaches()
            launched(GRANTED)
            reads(model(Stage.SCANNING, LinkOver.USB))

            plug()
            plug(REPLUGGED)

            attachedTimes(2)
            sent(1)
        }

    @Test
    fun `usb auto connect sends nothing when a device connected during the attach`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            whenever(host.open(GRANTED)).thenReturn(FD)
            whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
            launched(GRANTED, model = model(Stage.CONNECTING, LinkOver.BLUETOOTH))

            reads(model(Stage.IDLE, LinkOver.BLUETOOTH))
            attaching.complete(AttachResult.Attached)
            settle()

            attachedTimes(1)
            sent(0)
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING", "STOPPING"])
    fun `usb auto connect holds a plug until the summary is done when capture has no device`(stage: Stage) =
        runTest {
            attaches()
            launched(model = appModel(stage = stage))

            plug(GRANTED)
            reads(ALONE_SUMMARY)
            attachedTimes(0)
            sent(0)

            // DONE, with the same plug and nothing touched since.
            reads(NO_DEVICE)

            attachedTimes(1)
            sent(1)
            // Taken once: a later model finds it acted on.
            reads(model(Stage.IDLE, LinkOver.USB))
            reads(NO_DEVICE)
            sent(1)
        }

    @Test
    fun `usb auto connect holds a plug until done when plugged in at the summary of a capture with no device`() =
        runTest {
            attaches()
            launched(model = ALONE_SUMMARY)

            plug(GRANTED)
            attachedTimes(0)
            sent(0)

            reads(NO_DEVICE)

            sent(1)
        }

    @Test
    fun `usb auto connect connects at once when operator taps connect at the summary of a capture with no device`() =
        runTest {
            attaches()
            val gate = launched(model = ALONE_SUMMARY)
            plug(GRANTED)

            viewModel(gate).connectUsb()
            settle()
            sent(1)

            // DISCONNECT leaves the plug: the operator's own connect used it.
            reads(model(Stage.CONNECTING, LinkOver.USB))
            reads(NO_DEVICE)
            sent(1)
        }

    @Test
    fun `usb auto connect keeps holding a plug when another capture with no device starts from the summary`() =
        runTest {
            attaches()
            launched(model = appModel(stage = Stage.SCANNING))
            plug(GRANTED)
            reads(ALONE_SUMMARY)

            reads(appModel(stage = Stage.WAITING_FOR_FIX))
            reads(appModel(stage = Stage.SCANNING))
            reads(ALONE_SUMMARY)
            attachedTimes(0)
            sent(0)

            reads(NO_DEVICE)

            sent(1)
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["CONNECTING", "IDLE", "UPDATING"])
    fun `usb auto connect leaves a held plug when operator connects something else from the summary`(stage: Stage) =
        runTest {
            launched(model = appModel(stage = Stage.SCANNING))
            plug(GRANTED)
            reads(ALONE_SUMMARY)

            reads(model(stage, LinkOver.BLUETOOTH))
            // That link ends, or never opened.
            reads(NO_DEVICE)

            attachedTimes(0)
            sent(0)
        }

    @Test
    fun `usb auto connect leaves a held plug when operator connects something else with a second device plugged in`() =
        runTest {
            launched(model = appModel(stage = Stage.SCANNING))
            plug(GRANTED)
            plug(GRANTED, OTHER)
            reads(ALONE_SUMMARY)

            reads(model(Stage.CONNECTING, LinkOver.BLUETOOTH))
            reads(NO_DEVICE)
            plug(GRANTED)

            attachedTimes(0)
            sent(0)
        }

    @Test
    fun `usb auto connect connects a replug when operator had connected something else from the summary`() =
        runTest {
            attaches()
            launched(model = ALONE_SUMMARY)
            plug(GRANTED)
            reads(model(Stage.CONNECTING, LinkOver.BLUETOOTH))
            sent(0)

            // Never held, so the cable wins over the connect being made, as at launch.
            plug()
            plug(REPLUGGED)

            sent(1)
        }

    @Test
    fun `usb auto connect leaves a plug already acted on when a capture with no device ends`() =
        runTest {
            attaches()
            launched(GRANTED)
            reads(model(Stage.IDLE, LinkOver.USB))
            // The operator disconnects, then scans with the phone alone, the cable still in.
            reads(NO_DEVICE)
            reads(appModel(stage = Stage.SCANNING))
            reads(ALONE_SUMMARY)

            reads(NO_DEVICE)

            sent(1)
        }

    @Test
    fun `usb auto connect acts once on a new plug when the held one was pulled during the capture`() =
        runTest {
            attaches()
            launched(model = appModel(stage = Stage.SCANNING))
            plug(GRANTED)
            plug()
            reads(ALONE_SUMMARY)
            reads(NO_DEVICE)
            attachedTimes(0)
            sent(0)

            plug(REPLUGGED)
            reads(model(Stage.CONNECTING, LinkOver.USB))
            reads(NO_DEVICE)

            sent(1)
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["SCANNING", "SUMMARY"])
    fun `usb auto connect sends after done when a capture with no device started during the attach`(stage: Stage) =
        runTest {
            val attaching = attachesLater()
            launched(GRANTED)

            reads(appModel(stage = stage))
            attaching.complete(AttachResult.Attached)
            settle()
            reads(ALONE_SUMMARY)
            sent(0)

            reads(NO_DEVICE)

            attachedTimes(1)
            sent(1)
        }

    @Test
    fun `usb auto connect leaves the plug when operator connects something else after a capture that began during the attach`() =
        runTest {
            val attaching = attachesLater()
            launched(GRANTED)
            reads(ALONE_SUMMARY)
            attaching.complete(AttachResult.Attached)
            settle()

            reads(model(Stage.CONNECTING, LinkOver.BLUETOOTH))
            reads(NO_DEVICE)

            sent(0)
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING", "STOPPING", "SUMMARY"])
    fun `usb auto connect sends again after done when a capture with no device refused the connect`(stage: Stage) =
        runTest {
            attaches()
            launched()
            // START is with the core already, and the model does not show it yet.
            plug(GRANTED)
            sent(1)

            reads(appModel(stage = stage))
            reads(ALONE_SUMMARY)
            sent(1)
            reads(NO_DEVICE)

            attachedTimes(1)
            sent(2)
            // Taken once: a later capture with no device finds it acted on.
            reads(model(Stage.IDLE, LinkOver.USB))
            reads(NO_DEVICE)
            reads(ALONE_SUMMARY)
            reads(NO_DEVICE)
            sent(2)
        }

    @Test
    fun `usb auto connect leaves a refused plug when operator connects something else from the summary`() =
        runTest {
            attaches()
            launched()
            plug(GRANTED)
            reads(appModel(stage = Stage.SCANNING))
            reads(ALONE_SUMMARY)

            reads(model(Stage.CONNECTING, LinkOver.BLUETOOTH))
            reads(NO_DEVICE)

            sent(1)
        }

    /** Each [seen] is the only model of the connect that arrived, since models are conflated. */
    @ParameterizedTest
    @MethodSource("takenConnects")
    fun `usb auto connect leaves a plug whose connect was taken when a capture with no device follows`(seen: AppModel) =
        runTest {
            attaches()
            launched(GRANTED)

            reads(seen)
            reads(appModel(stage = Stage.SCANNING))
            reads(ALONE_SUMMARY)
            reads(NO_DEVICE)

            sent(1)
        }

    @Test
    fun `usb auto connect leaves a new plug the operator passed over when an earlier one had been sent`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            attaches()
            whenever(host.open(REPLUGGED)).thenReturn(FD + 1)
            whenever { ports.attach(FD + 1) }.doSuspendableAnswer { attaching.await() }
            val gate = launched(GRANTED)
            plug()
            plug(REPLUGGED)
            viewModel(gate).cancel()
            attaching.complete(AttachResult.Attached)
            settle()

            reads(appModel(stage = Stage.SCANNING))
            reads(ALONE_SUMMARY)
            reads(NO_DEVICE)

            sent(1)
        }

    /** Android opens [GRANTED], and Rust answers for it once the result completes. */
    private fun attachesLater(): CompletableDeferred<AttachResult> {
        val attaching = CompletableDeferred<AttachResult>()
        whenever(host.open(GRANTED)).thenReturn(FD)
        whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
        return attaching
    }

    /** The Device tab over [gate], with Bluetooth granted, so no test here reaches a permission message. */
    private fun viewModel(gate: UsbGate): DeviceViewModel {
        val permissions = mock<PermissionGate>()
        whenever(permissions.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, Grant.NotAsked, Grant.NotAsked)))
        whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
        return DeviceViewModel(
            core,
            permissions,
            BluetoothPrompter(permissions, skipped),
            LocationPrompter(permissions, skipped),
            NotificationPrompter(permissions, skipped),
            gate,
            mock(),
        )
    }

    /** The operator makes [choice] on the Device tab while a granted device at launch is attached. */
    private fun TestScope.chosenDuringAttach(choice: DeviceViewModel.() -> Unit) {
        val attaching = CompletableDeferred<AttachResult>()
        whenever(host.open(any())).thenReturn(FD)
        whenever { ports.attach(FD) }.doSuspendableAnswer { attaching.await() }
        val gate = launched(GRANTED)
        viewModel(gate).choice()
        settle()

        attaching.complete(AttachResult.Attached)
        settle()

        attachedTimes(1)
        sent(0)
    }

    @Test
    fun `usb auto connect sends nothing when operator cancels during the attach`() =
        runTest {
            chosenDuringAttach { cancel() }
        }

    @Test
    fun `usb auto connect sends nothing when operator picks a nearby device during the attach`() =
        runTest {
            chosenDuringAttach { pick("44:C0") }
        }

    @Test
    fun `usb auto connect sends nothing when operator finds devices during the attach`() =
        runTest {
            chosenDuringAttach { find() }
        }

    @Test
    fun `usb auto connect sends nothing when operator simulates during the attach`() =
        runTest {
            chosenDuringAttach { simulate() }
        }

    @Test
    fun `usb auto connect connects a replug after operator chose another link`() =
        runTest {
            chosenDuringAttach { cancel() }

            plug()
            plug(REPLUGGED)

            attachedTimes(2)
            sent(1)
        }

    @Test
    fun `usb auto connect leaves the gate to attach a capture's replug when operator chooses another link`() =
        runTest {
            val attaching = CompletableDeferred<AttachResult>()
            attaches()
            whenever(host.open(REPLUGGED)).thenReturn(FD + 1)
            whenever { ports.attach(FD + 1) }.doSuspendableAnswer { attaching.await() }
            val gate = launched(GRANTED)
            reads(model(Stage.SCANNING, LinkOver.USB))
            plug()
            plug(REPLUGGED)

            viewModel(gate).find()
            settle()
            attaching.complete(AttachResult.Attached)
            settle()

            assertEquals(UsbState.Attached, gate.state.value)
            sent(1)
        }

    @Test
    fun `usb auto connect connects when the grant follows operator's refusal`() =
        runTest {
            attaches()
            whenever { host.requestPermission(UNGRANTED) }.thenReturn(false)
            val gate = launched(UNGRANTED)
            viewModel(gate).connectUsb()
            settle()

            plug(GRANTED)

            attachedTimes(1)
            sent(1)
        }

    @Test
    fun `usb auto connect leaves the link to the operator when their connect brought the grant`() =
        runTest {
            attaches()
            val answer = CompletableDeferred<Boolean>()
            whenever { host.requestPermission(UNGRANTED) }.doSuspendableAnswer { answer.await() }
            val gate = launched(UNGRANTED)
            val device = viewModel(gate)

            device.connectUsb()
            settle()
            // The host reads the grant, then passes the answer on.
            plug(GRANTED)
            answer.complete(true)
            settle()

            attachedTimes(1)
            sent(1)
        }

    @Test
    fun `usb auto connect waits when two devices are plugged in`() =
        runTest {
            launched(GRANTED, OTHER)
            attachedTimes(0)
            sent(0)

            attaches()
            plug(GRANTED)

            verify(host).open(GRANTED)
            sent(1)
        }

    private companion object {
        const val FD = 41

        val UNGRANTED = UsbBridge(id = 1, granted = false)
        val GRANTED = UsbBridge(id = 1, granted = true)
        val OTHER = UsbBridge(id = 2, granted = true)

        /** The first device plugged in again: a plug of its own, and the grant kept. */
        val REPLUGGED = UsbBridge(id = 3, granted = true)

        val NO_DEVICE = appModel()

        /** What a `ConnectUsb` the core took can show: its link, or how it ended with none open. */
        @JvmStatic
        fun takenConnects() =
            listOf(
                model(Stage.CONNECTING, LinkOver.USB),
                model(Stage.IDLE, LinkOver.USB),
                // The wait for the device gave up.
                appModel(device = deviceModel(connect = connectModel(problem = problem(Remedy.RETRY, over = LinkOver.USB)))),
                // The port did not open: a notice alone, and no link at any time.
                appModel(notice = Notice(id = 1UL, line = TextLine("could not connect to the device", Tone.FAULT))),
            )

        /** The summary of a capture that had no device. */
        val ALONE_SUMMARY = appModel(stage = Stage.SUMMARY)

        fun model(
            stage: Stage,
            over: LinkOver,
        ) = appModel(stage = stage, link = LinkModel(over, up = stage != Stage.CONNECTING, line = TextLine("", Tone.TEXT)))
    }
}
