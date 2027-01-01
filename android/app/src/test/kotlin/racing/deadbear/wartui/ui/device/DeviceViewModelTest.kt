package racing.deadbear.wartui.ui.device

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withContext
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
import org.junit.jupiter.params.provider.EnumSource
import org.junit.jupiter.params.provider.MethodSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.doAnswer
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.bridgeCard
import racing.deadbear.wartui.appcore.connectModel
import racing.deadbear.wartui.appcore.deviceModel
import racing.deadbear.wartui.appcore.forgetConfirmOverBluetooth
import racing.deadbear.wartui.appcore.nodeCard
import racing.deadbear.wartui.appcore.problem
import racing.deadbear.wartui.appcore.receiverCard
import racing.deadbear.wartui.appcore.rowCard
import racing.deadbear.wartui.appcore.settingsModel
import racing.deadbear.wartui.appcore.updateOffer
import racing.deadbear.wartui.appcore.updateOutcome
import racing.deadbear.wartui.appcore.updateRunning
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Confirm
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.DeviceModel
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.NearbyBridge
import racing.deadbear.wartui.core.PairingShown
import racing.deadbear.wartui.core.Remedy
import racing.deadbear.wartui.core.RowKind
import racing.deadbear.wartui.core.SettingsGroup
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.SettingsModel
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.UpdateModel
import racing.deadbear.wartui.core.UpdateOffer
import racing.deadbear.wartui.core.UpdateOutcome
import racing.deadbear.wartui.core.UpdateRunning
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.SkippedMessages
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.permissions.of
import racing.deadbear.wartui.platform.usb.UsbFailure
import racing.deadbear.wartui.platform.usb.UsbGate
import racing.deadbear.wartui.platform.usb.UsbState
import java.io.File

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class DeviceViewModelTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var gate: PermissionGate

    @Mock private lateinit var usb: UsbGate

    @Mock private lateinit var screens: SystemScreens

    /** Read wherever a test reaches the prompter's message, which not every test does. */
    @Mock(strictness = Mock.Strictness.LENIENT)
    private lateinit var skipped: SkippedMessages

    private val dispatcher = StandardTestDispatcher()

    private val models = MutableStateFlow(appModel())

    private val permissions = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked))

    private val port = MutableStateFlow<UsbState>(UsbState.Absent)

    /** The messages the store holds as answered NO THANKS. */
    private val held = MutableStateFlow<Set<AppPermission>>(emptySet())

    /** The prompters the last [viewModel] took, so a test can answer their messages. */
    private lateinit var bluetooth: BluetoothPrompter

    private lateinit var location: LocationPrompter

    private lateinit var notifications: NotificationPrompter

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun TestScope.viewModel(
        model: AppModel = appModel(),
        debug: Boolean = true,
        selected: Boolean = true,
    ): DeviceViewModel {
        models.value = model
        whenever(core.models).thenReturn(models)
        whenever(gate.state).thenReturn(permissions)
        whenever(usb.state).thenReturn(port)
        whenever(skipped.skipped).thenReturn(held)
        bluetooth = BluetoothPrompter(gate, skipped)
        location = LocationPrompter(gate, skipped)
        notifications = NotificationPrompter(gate, skipped)
        return DeviceViewModel(core, gate, bluetooth, location, notifications, usb, screens, debug).also {
            it.tabSelected(selected)
            advanceUntilIdle()
        }
    }

    /** NO THANKS on Bluetooth's message is kept, as the phone's store keeps it. */
    private fun bluetoothSkipHolds() {
        whenever(skipped.skip(AppPermission.Bluetooth)).doAnswer {
            held.value = held.value + AppPermission.Bluetooth
        }
    }

    /** The gate reads Bluetooth as [grant], and location as granted. */
    private fun bluetoothReads(grant: Grant) {
        permissions.value = PermissionState(grant, Grant.Granted, Grant.NotAsked)
    }

    /** Android's dialog for [permission] leaves the gate's state as [change] gives it, as the platform's gate does. */
    private fun requestGrants(
        permission: AppPermission,
        change: (PermissionState) -> PermissionState,
    ) {
        whenever { gate.request(permission) }.thenAnswer {
            permissions.value = change(permissions.value)
            permissions.value.of(permission)
        }
    }

    private fun connected(
        device: DeviceModel,
        stage: Stage = Stage.IDLE,
        settings: SettingsModel = settingsModel(),
    ) = appModel(
        stage = stage,
        link = LinkModel(LinkOver.BLUETOOTH, up = true, line = TextLine("BT 44:C0 up", Tone.OK)),
        device = device,
        settings = settings,
    )

    private fun finding(device: DeviceModel) = appModel(stage = Stage.NO_BRIDGE, device = device)

    private fun sent(intent: DeviceIntent) = verify(core).send(WartuiIntent.Device(intent))

    private fun sentSettings(intent: SettingsIntent) = verify(core).send(WartuiIntent.Settings(intent))

    private val fan = rowCard(SettingsRow.FAN)

    private val formatAsked = Confirm(ticket = 7UL, line = TextLine("erase everything on the 29.7 GB card?", Tone.WARNING))

    private fun DeviceViewModel.connectedState() = assertInstanceOf(DeviceUiState.Connected::class.java, uiState.value)

    private fun DeviceViewModel.findingState() = assertInstanceOf(DeviceUiState.Finding::class.java, uiState.value)

    private fun DeviceViewModel.connectingState() = assertInstanceOf(DeviceUiState.Connecting::class.java, uiState.value)

    private fun bluetoothGranted() = PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked)

    @Test
    fun `device view model sends find devices when tapped`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Granted)
            val device = viewModel()

            device.find()
            advanceUntilIdle()

            sent(DeviceIntent.FindBridges)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model asks for bluetooth before finding when never asked`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            whenever { gate.request(AppPermission.Bluetooth) }.thenReturn(Grant.Granted)
            val device = viewModel()

            device.find()
            advanceUntilIdle()
            bluetooth.proceed()
            advanceUntilIdle()

            // The order is the behavior: the system's request comes before the survey.
            inOrder(gate, core) {
                verifyBlocking(gate) { request(AppPermission.Bluetooth) }
                verify(core).send(WartuiIntent.Device(DeviceIntent.FindBridges))
            }
        }

    @Test
    fun `device view model sends find devices when permission is refused`() =
        runTest(dispatcher) {
            // A refusal comes back as the model's problem, which offers ALLOW BLUETOOTH.
            bluetoothReads(Grant.NotAsked)
            whenever { gate.request(AppPermission.Bluetooth) }.thenReturn(Grant.Denied)
            val device = viewModel()

            device.find()
            advanceUntilIdle()
            bluetooth.proceed()
            advanceUntilIdle()

            sent(DeviceIntent.FindBridges)
        }

    @Test
    fun `device view model sends nothing when app starts`() =
        runTest(dispatcher) {
            // The core connects a remembered device itself.
            val remembered = NearbyBridge("wartui 44:C0", "44:C0", remembered = true)
            viewModel(finding(deviceModel(connect = connectModel(nearby = listOf(remembered)))))

            verify(core, never()).send(any())
            verifyBlocking(gate, never()) { request(any()) }
            verifyNoInteractions(screens)
        }

    @Test
    fun `device view model sends connect when device is picked`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Granted)
            val device = viewModel()

            device.pick("44:C0")
            advanceUntilIdle()

            sent(DeviceIntent.Connect("44:C0"))
        }

    @Test
    fun `device view model locks retry when model counts down`() =
        runTest(dispatcher) {
            val connect = connectModel(problem = problem(Remedy.RETRY, bridge = "44:C0"), retryInS = 22u)
            val device = viewModel(finding(deviceModel(connect = connect)))

            val state = device.findingState()

            assertEquals(22u, state.retryInS)
            assertEquals(listOf(RemedyButton.TryAgain), state.problem?.buttons)
            assertEquals(22u, state.problem?.retryInS)
        }

    @Test
    fun `device view model locks device rows and remedies when a search runs or a retry counts down`() =
        runTest(dispatcher) {
            val nearby = listOf(NearbyBridge("wartui 44:C0", "44:C0", remembered = false))
            val idle = connectModel(nearby = nearby, problem = problem(Remedy.GRANT_BLUETOOTH))
            val device = viewModel(finding(deviceModel(connect = idle)))

            val open = device.findingState()
            assertFalse(open.locked)
            assertTrue(open.problem?.enables(RemedyButton.Allow) == true)

            models.value = finding(deviceModel(connect = idle.copy(problem = problem(Remedy.TURN_BLUETOOTH_ON), searching = true)))
            advanceUntilIdle()
            val searching = device.findingState()
            assertTrue(searching.locked)
            assertFalse(searching.problem?.enables(RemedyButton.TurnOn) ?: true)

            models.value =
                finding(deviceModel(connect = idle.copy(problem = problem(Remedy.POWER_CYCLE_BRIDGE, bridge = "44:C0"), retryInS = 22u)))
            advanceUntilIdle()
            val counting = device.findingState()
            assertTrue(counting.locked)
            assertFalse(counting.problem?.enables(RemedyButton.TryAgain) ?: true)
            // BLUETOOTH SETTINGS only opens a system screen, so it stays open.
            assertTrue(counting.problem?.enables(RemedyButton.BluetoothSettings) == true)
        }

    @Test
    fun `device view model opens bluetooth settings when remedy asks`() =
        runTest(dispatcher) {
            val connect = connectModel(problem = problem(Remedy.FORGET_IN_SYSTEM_SETTINGS, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            assertEquals(listOf(RemedyButton.BluetoothSettings), device.findingState().problem?.buttons)
            device.remedy(RemedyButton.BluetoothSettings)
            advanceUntilIdle()

            verify(screens).bluetoothSettings()
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model retries connect when problem names a device`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Granted)
            val connect = connectModel(problem = problem(Remedy.RETRY, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.TryAgain)
            advanceUntilIdle()

            sent(DeviceIntent.Connect("44:C0"))
        }

    @Test
    fun `device view model tries again when bluetooth is switched on`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Granted)
            whenever { screens.enableBluetooth() }.thenReturn(true)
            val connect = connectModel(problem = problem(Remedy.TURN_BLUETOOTH_ON))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.TurnOn)
            advanceUntilIdle()

            // The problem named no device, so the retry is a survey.
            sent(DeviceIntent.FindBridges)
        }

    @Test
    fun `device view model tries again when bluetooth is allowed in settings`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.DeniedForGood)
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            viewModel(finding(deviceModel(connect = connect)))

            // The operator comes back from Android's settings, and resume reads the grant again.
            permissions.value = bluetoothGranted()
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.Connect("44:C0")))
            verify(core, times(1)).send(any())
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model searches again when bluetooth is allowed in settings and problem names no device`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Denied)
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH))
            viewModel(finding(deviceModel(connect = connect)))

            permissions.value = bluetoothGranted()
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.FindBridges))
            verify(core, times(1)).send(any())
        }

    @Test
    fun `device view model does not try again when grant changes with no permission problem`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Denied)
            val connect = connectModel(problem = problem(Remedy.RETRY, bridge = "44:C0"))
            viewModel(finding(deviceModel(connect = connect)))

            permissions.value = bluetoothGranted()
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model does not try again when bluetooth reads granted at start`() =
        runTest(dispatcher) {
            // Only a change is a grant: the tab may open on a problem the core has yet to clear.
            bluetoothReads(Grant.Granted)
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            viewModel(finding(deviceModel(connect = connect)))

            permissions.value = permissions.value.copy(notifications = Grant.Granted)
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends one retry when allow bluetooth is granted from the prompt`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Denied)
            // The gate reads the grant again as the system answers, as the platform's gate does.
            whenever { gate.request(AppPermission.Bluetooth) }.thenAnswer {
                permissions.value = bluetoothGranted()
                Grant.Granted
            }
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.Allow)
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.Connect("44:C0")))
            verify(core, times(1)).send(any())
        }

    @Test
    fun `device view model retries when allow is tapped and bluetooth reads granted`() =
        runTest(dispatcher) {
            // No change comes, so the tap retries itself.
            bluetoothReads(Grant.Granted)
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.Allow)
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.Connect("44:C0")))
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model opens app settings when allow is tapped and bluetooth is refused for good`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.DeniedForGood)
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.Allow)
            advanceUntilIdle()

            verify(screens).appSettings()
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model shows no try again on finding when problem names no device`() =
        runTest(dispatcher) {
            // FIND DEVICES is the survey a retry naming no device would send.
            val none = connectModel(problem = problem(Remedy.RETRY))
            val device = viewModel(finding(deviceModel(connect = none)))
            assertEquals(emptyList<RemedyButton>(), device.findingState().problem?.buttons)

            models.value = finding(deviceModel(connect = none.copy(problem = problem(Remedy.POWER_CYCLE_BRIDGE))))
            advanceUntilIdle()
            assertEquals(listOf(RemedyButton.BluetoothSettings), device.findingState().problem?.buttons)
        }

    @Test
    fun `device view model shows try again on finding when problem names a device`() =
        runTest(dispatcher) {
            val connect = connectModel(problem = problem(Remedy.RETRY, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            assertEquals(listOf(RemedyButton.TryAgain), device.findingState().problem?.buttons)
        }

    @Test
    fun `device view model shows try again on connecting when problem names no device`() =
        runTest(dispatcher) {
            val connect = connectModel(problem = problem(Remedy.RETRY))
            val device = viewModel(appModel(stage = Stage.CONNECTING, device = deviceModel(connect = connect)))

            assertEquals(listOf(RemedyButton.TryAgain), device.connectingState().problem?.buttons)
        }

    /** The device settings page as it stands, after the gear is tapped. */
    private fun TestScope.settingsOf(device: DeviceViewModel): DeviceSettingsShown? {
        device.openSettings()
        advanceUntilIdle()
        return device.connectedState().settings
    }

    @Test
    fun `device view model opens settings when gear is tapped`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            assertNull(device.connectedState().settings)

            val settings = settingsOf(device)

            assertEquals(
                DeviceSettingsShown(
                    rows = emptyList(),
                    sd = null,
                    canFormatSd = false,
                    formatConfirm = null,
                    dirty = false,
                    bonds = TextLine("1 of 4 pairings used", Tone.TEXT),
                    pairing = PairingShown.Closed,
                    lock = null,
                    pairingOffered = true,
                    forgetLock = null,
                ),
                settings,
            )
        }

    @Test
    fun `device view model shows pairings unknown in settings when card has no count`() =
        runTest(dispatcher) {
            val unknown = TextLine("pairings unknown", Tone.HINT)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(bonds = unknown))))

            assertEquals(unknown, settingsOf(device)?.bonds)
        }

    @Test
    fun `device view model closes settings when back is tapped`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            settingsOf(device)

            device.closeSettings()
            advanceUntilIdle()

            assertNull(device.connectedState().settings)
        }

    @Test
    fun `device view model returns card when settings opened from gear close`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            settingsOf(device)

            assertEquals(SettingsOrigin.Card, device.closeSettings())
        }

    @Test
    fun `device view model returns settings tab when settings opened from settings tab close`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            device.openSettings(SettingsOrigin.SettingsTab)
            advanceUntilIdle()
            assertNotNull(device.connectedState().settings)

            assertEquals(SettingsOrigin.SettingsTab, device.closeSettings())
            advanceUntilIdle()

            assertNull(device.connectedState().settings)
        }

    @Test
    fun `device view model returns no origin when settings close while not open`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))

            assertNull(device.closeSettings())
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model returns no origin when settings close a second time`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            device.openSettings(SettingsOrigin.SettingsTab)
            device.closeSettings()

            assertNull(device.closeSettings())
            advanceUntilIdle()

            verify(core, times(1)).send(any())
        }

    @Test
    fun `device view model returns no origin when settings close after card goes`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            device.openSettings(SettingsOrigin.SettingsTab)
            advanceUntilIdle()

            models.value = connected(deviceModel(bridge = null))
            advanceUntilIdle()
            models.value = connected(deviceModel(bridge = bridgeCard()))
            advanceUntilIdle()

            assertNull(device.connectedState().settings)
            assertNull(device.closeSettings())
        }

    @Test
    fun `device view model discards when settings opened from settings tab close with rows staged`() =
        runTest(dispatcher) {
            val staged = settingsModel(rows = listOf(fan), dirty = true)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = staged))
            device.openSettings(SettingsOrigin.SettingsTab)

            device.closeSettings()
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Settings(SettingsIntent.Discard))
            verify(core, times(1)).send(any())
        }

    @Test
    fun `device view model discards when settings close with nothing staged`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))

            device.openSettings()
            device.closeSettings()
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Settings(SettingsIntent.Discard))
            verify(core, times(1)).send(any())
        }

    @Test
    fun `device view model discards and closes settings when back is tapped with rows staged`() =
        runTest(dispatcher) {
            val staged = settingsModel(rows = listOf(fan), dirty = true)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = staged))
            settingsOf(device)

            device.closeSettings()
            advanceUntilIdle()

            assertNull(device.connectedState().settings)
            verify(core, times(1)).send(WartuiIntent.Settings(SettingsIntent.Discard))
            verify(core, times(1)).send(any())
        }

    @Test
    fun `device view model sends nothing when settings close because card goes with rows staged`() =
        runTest(dispatcher) {
            val staged = settingsModel(rows = listOf(fan), dirty = true)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = staged))
            settingsOf(device)

            models.value = connected(deviceModel(bridge = null), settings = staged)
            advanceUntilIdle()

            assertNull(device.connectedState().settings)
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends open pairing when allowed from settings`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            settingsOf(device)

            device.openPairing()
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.OpenPairing))
        }

    @Test
    fun `device view model hides pairing when linked over bluetooth`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(pairingOffered = false))))

            val settings = settingsOf(device)

            assertEquals(false, settings?.pairingOffered)
            assertEquals(false, settings?.pairingTakesTap)
        }

    @Test
    fun `device view model offers pairing when linked over usb`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(pairingOffered = true))))

            val settings = settingsOf(device)

            assertEquals(true, settings?.pairingOffered)
            assertEquals(true, settings?.pairingTakesTap)
        }

    @Test
    fun `device view model locks pairing when window is open`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(pairing = PairingShown.Open(102u)))))

            val settings = settingsOf(device)

            assertEquals(PairingShown.Open(102u), settings?.pairing)
            assertEquals(false, settings?.pairingTakesTap)
        }

    @Test
    fun `device view model locks pairing with model reason when device holds no bond`() =
        runTest(dispatcher) {
            val lock = TextLine("open until a phone or computer pairs", Tone.HINT)
            val card = bridgeCard(pairing = PairingShown.UntilBonded, pairingLock = lock)
            val device = viewModel(connected(deviceModel(bridge = card)))

            val settings = settingsOf(device)

            assertEquals(lock, settings?.lock)
            assertEquals(false, settings?.pairingTakesTap)
        }

    @Test
    fun `device view model drops pairing explanation when window is open until bonded`() =
        runTest(dispatcher) {
            val lock = TextLine("open until a phone or computer pairs", Tone.HINT)
            val card = bridgeCard(pairing = PairingShown.UntilBonded, pairingLock = lock)
            val device = viewModel(connected(deviceModel(bridge = card)))

            val settings = settingsOf(device)

            assertEquals(false, settings?.pairingExplained)
            assertEquals(lock, settings?.lock)
        }

    @ParameterizedTest
    @MethodSource("windowsNotUntilBonded")
    fun `device view model explains pairing when window is not open until bonded`(pairing: PairingShown) =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(pairing = pairing))))

            val settings = settingsOf(device)

            assertEquals(true, settings?.pairingExplained)
        }

    @Test
    fun `device view model opens settings and locks pairing when link is down`() =
        runTest(dispatcher) {
            val lock = TextLine("link down", Tone.HINT)
            val down = connected(deviceModel(bridge = bridgeCard(pairingLock = lock))).copy(link = link(LinkOver.BLUETOOTH, up = false))
            val device = viewModel(down)

            val settings = settingsOf(device)

            assertEquals(lock, settings?.lock)
            assertEquals(false, settings?.pairingTakesTap)
        }

    @Test
    fun `device view model keeps settings open when stage changes`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            settingsOf(device)

            // A fix arriving or a scan starting must not take the page away mid-edit.
            models.value = connected(deviceModel(bridge = bridgeCard()), Stage.WAITING_FOR_FIX)
            advanceUntilIdle()
            assertNotNull(device.connectedState().settings)

            models.value = connected(deviceModel(bridge = bridgeCard()), Stage.SCANNING)
            advanceUntilIdle()
            assertNotNull(device.connectedState().settings)
        }

    @Test
    fun `device view model closes settings when card goes`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            settingsOf(device)

            models.value = connected(deviceModel(bridge = null))
            advanceUntilIdle()
            assertNull(device.connectedState().settings)

            models.value = connected(deviceModel(bridge = bridgeCard()))
            advanceUntilIdle()
            assertNull(device.connectedState().settings)
        }

    @Test
    fun `device view model closes settings when device is disconnected`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            settingsOf(device)

            models.value = finding(deviceModel())
            advanceUntilIdle()
            models.value = connected(deviceModel(bridge = bridgeCard()))
            advanceUntilIdle()

            assertNull(device.connectedState().settings)
        }

    @Test
    fun `device view model opens no settings when card is not given`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = null)))

            assertNull(settingsOf(device))
        }

    @Test
    fun `device view model shows only device rows in settings`() =
        runTest(dispatcher) {
            val wait = rowCard(SettingsRow.WAIT_FOR_FIX, SettingsGroup.PHONE, RowKind.Switch(true), "on")
            val pool = rowCard(SettingsRow.POOL, value = "US")
            val sd = TextLine("SD 29.7 GB, 29.6 GB free", Tone.TEXT)
            val model = settingsModel(rows = listOf(wait, pool, fan), sd = sd, canFormatSd = true, dirty = true)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = model))

            val settings = settingsOf(device)

            assertEquals(listOf(pool, fan), settings?.rows)
            assertEquals(sd, settings?.sd)
            assertEquals(true, settings?.canFormatSd)
            assertEquals(true, settings?.dirty)
        }

    @Test
    fun `device view model sends step when device row is nudged or toggled`() =
        runTest(dispatcher) {
            val wardriveEsp = rowCard(SettingsRow.WARDRIVE_ESP, kind = RowKind.Switch(false), value = "off")
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(rows = listOf(fan, wardriveEsp))))
            settingsOf(device)

            device.nudge(SettingsRow.FAN, 1)
            device.nudge(SettingsRow.FAN, -1)
            device.toggle(SettingsRow.WARDRIVE_ESP)

            sentSettings(SettingsIntent.Step(SettingsRow.FAN, 1))
            sentSettings(SettingsIntent.Step(SettingsRow.FAN, -1))
            // A switch flips on a step of 1, whichever way it stands.
            sentSettings(SettingsIntent.Step(SettingsRow.WARDRIVE_ESP, 1))
            // Staged: nothing reaches the device until APPLY.
            verify(core, never()).send(WartuiIntent.Settings(SettingsIntent.Apply))
        }

    @Test
    fun `device view model does not step when row is the phone's`() =
        runTest(dispatcher) {
            val wait = rowCard(SettingsRow.WAIT_FOR_FIX, SettingsGroup.PHONE, RowKind.Switch(true), "on")
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(rows = listOf(wait))))

            device.toggle(SettingsRow.WAIT_FOR_FIX)
            device.nudge(SettingsRow.WAIT_FOR_FIX, 1)
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model does not step when row cannot move that way`() =
        runTest(dispatcher) {
            val top = rowCard(SettingsRow.FAN, value = "100%", canStepUp = false)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(rows = listOf(top))))

            device.nudge(SettingsRow.FAN, 1)
            device.nudge(SettingsRow.FAN, -1)

            verify(core, never()).send(WartuiIntent.Settings(SettingsIntent.Step(SettingsRow.FAN, 1)))
            sentSettings(SettingsIntent.Step(SettingsRow.FAN, -1))
        }

    @ParameterizedTest
    @CsvSource(
        "IDLE, false, no device",
        "UPDATING, true, an update is running",
    )
    fun `device view model does not step and shows model reason when row is locked`(
        stage: Stage,
        up: Boolean,
        reason: String,
    ) = runTest(dispatcher) {
        val lock = TextLine(reason, Tone.HINT)
        val locked = rowCard(SettingsRow.FAN, lock = lock, canStepDown = false, canStepUp = false)
        val wardriveEsp = rowCard(SettingsRow.WARDRIVE_ESP, kind = RowKind.Switch(true), value = "on", lock = lock)
        val rows = settingsModel(rows = listOf(locked, wardriveEsp))
        val model = connected(deviceModel(bridge = bridgeCard()), stage, rows).copy(link = link(LinkOver.BLUETOOTH, up))
        val device = viewModel(model)

        val settings = settingsOf(device)
        device.nudge(SettingsRow.FAN, 1)
        device.nudge(SettingsRow.FAN, -1)
        device.toggle(SettingsRow.WARDRIVE_ESP)
        advanceUntilIdle()

        assertEquals(listOf(lock, lock), settings?.rows?.map { it.lock })
        verify(core, never()).send(any())
    }

    @Test
    fun `device view model sends apply and discard when tapped`() =
        runTest(dispatcher) {
            val device =
                viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(rows = listOf(fan), dirty = true)))
            settingsOf(device)

            device.applySettings()
            device.discardSettings()

            sentSettings(SettingsIntent.Apply)
            sentSettings(SettingsIntent.Discard)
        }

    @Test
    fun `device view model asks to format when model can format`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(canFormatSd = true)))
            settingsOf(device)

            device.formatSd()
            models.value = connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(sdFormat = formatAsked))
            advanceUntilIdle()

            sentSettings(SettingsIntent.FormatSd)
            assertEquals(formatAsked.line, device.connectedState().settings?.formatConfirm)
        }

    @Test
    fun `device view model sends no format when model cannot format`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(canFormatSd = false)))
            settingsOf(device)

            device.formatSd()
            advanceUntilIdle()

            assertEquals(false, device.connectedState().settings?.canFormatSd)
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends confirm with ticket when format is approved`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(sdFormat = formatAsked)))

            device.confirmFormat()

            sentSettings(SettingsIntent.ConfirmFormatSd(7UL))
        }

    @Test
    fun `device view model sends nothing when format is approved and no confirmation is up`() =
        runTest(dispatcher) {
            // The model closed the confirmation, as the device going does, before the yes landed.
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))

            device.confirmFormat()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model cancels format when no is tapped`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard()), settings = settingsModel(sdFormat = formatAsked)))

            device.cancelFormat()

            sentSettings(SettingsIntent.CancelFormatSd)
            verify(core, never()).send(WartuiIntent.Settings(SettingsIntent.ConfirmFormatSd(formatAsked.ticket)))
        }

    /** FORGET ALL PAIRINGS tapped from the settings page, which the gear opened. */
    private fun TestScope.forgetFromSettings(device: DeviceViewModel) {
        settingsOf(device)
        device.forgetPairings()
        advanceUntilIdle()
    }

    @Test
    fun `device view model opens forget confirmation over settings when forget all pairings is tapped`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))

            forgetFromSettings(device)

            assertEquals(Confirming.ForgetPairings(forgetConfirmOverBluetooth), device.connectedState().confirming)
            // The confirmation is a sheet over the page, which stays open under it.
            assertNotNull(device.connectedState().settings)
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model carries model lines when forget confirmation opens`() =
        runTest(dispatcher) {
            val overUsb =
                listOf(
                    TextLine("forget every pairing?", Tone.TEXT),
                    TextLine("every phone and computer paired with this device must pair again", Tone.WARNING),
                )
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(forgetConfirm = overUsb))))

            forgetFromSettings(device)

            assertEquals(Confirming.ForgetPairings(overUsb), device.connectedState().confirming)
        }

    @Test
    fun `device view model sends nothing and closes forget confirmation when no is tapped`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            forgetFromSettings(device)

            device.cancelConfirm()
            device.confirmForgetPairings()
            advanceUntilIdle()

            assertNull(device.connectedState().confirming)
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends one forget pairings when confirm is tapped twice`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            forgetFromSettings(device)

            device.confirmForgetPairings()
            device.confirmForgetPairings()
            advanceUntilIdle()

            sentAlone(DeviceIntent.ForgetPairings)
            assertNull(device.connectedState().confirming)
        }

    @ParameterizedTest
    @CsvSource(
        "IDLE, false, link down",
        "UPDATING, true, an update is running",
        "SCANNING, true, a scan is running",
    )
    fun `device view model opens no forget confirmation and shows model reason when forget is locked`(
        stage: Stage,
        up: Boolean,
        reason: String,
    ) = runTest(dispatcher) {
        val lock = TextLine(reason, Tone.HINT)
        val model = connected(deviceModel(bridge = bridgeCard(forgetLock = lock)), stage).copy(link = link(LinkOver.BLUETOOTH, up))
        val device = viewModel(model)

        val settings = settingsOf(device)
        device.forgetPairings()
        device.confirmForgetPairings()
        advanceUntilIdle()

        assertEquals(lock, settings?.forgetLock)
        assertNull(device.connectedState().confirming)
        verify(core, never()).send(any())
    }

    @Test
    fun `device view model drops forget confirmation when stage changes`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            forgetFromSettings(device)

            models.value = connected(deviceModel(bridge = bridgeCard()), Stage.SUMMARY)
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)

            // Back at the stage it was asked at, it stays closed.
            models.value = connected(deviceModel(bridge = bridgeCard()))
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)
            device.confirmForgetPairings()
            advanceUntilIdle()
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model drops forget confirmation when lock appears or card goes`() =
        runTest(dispatcher) {
            val open = connected(deviceModel(bridge = bridgeCard()))
            val device = viewModel(open)
            forgetFromSettings(device)

            models.value = connected(deviceModel(bridge = bridgeCard(forgetLock = TextLine("link down", Tone.HINT))))
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)

            models.value = open
            advanceUntilIdle()
            forgetFromSettings(device)
            models.value = connected(deviceModel(bridge = null))
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model sends no forget pairings when lock appears before confirm`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))
            forgetFromSettings(device)

            models.value = connected(deviceModel(bridge = bridgeCard(forgetLock = TextLine("link down", Tone.HINT))))
            // YES lands before the ViewModel collects the lock, so the tap reads the lock itself.
            device.confirmForgetPairings()
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model hides sky when tab is left`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(), receiver = receiverCard())))

            device.showSky(true)
            advanceUntilIdle()
            assertTrue(device.connectedState().skyOpen)
            device.hidden()
            // A second leave finds the sky closed and sends nothing more.
            device.hidden()
            advanceUntilIdle()

            sent(DeviceIntent.ShowSky(true))
            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.ShowSky(false)))
            assertFalse(device.connectedState().skyOpen)
        }

    @Test
    fun `device view model confirms disconnect when model asks`() =
        runTest(dispatcher) {
            val line = TextLine("stop the capture and disconnect?", Tone.WARNING)
            val model = connected(deviceModel(bridge = bridgeCard(), disconnectConfirm = line), Stage.SCANNING)
            val device = viewModel(model)

            device.disconnect()
            advanceUntilIdle()
            verify(core, never()).send(any())
            assertEquals(Confirming.Disconnect(line), device.connectedState().confirming)
            device.confirmDisconnect()
            advanceUntilIdle()

            sent(DeviceIntent.Disconnect)
            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model sends one disconnect when confirm is tapped twice`() =
        runTest(dispatcher) {
            val line = TextLine("stop the capture and disconnect?", Tone.WARNING)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(), disconnectConfirm = line), Stage.SCANNING))

            device.disconnect()
            device.confirmDisconnect()
            device.confirmDisconnect()
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.Disconnect))
        }

    @Test
    fun `device view model draws one tile per slot when device has ten`() =
        runTest(dispatcher) {
            val nodes = listOf(nodeCard(slot = 0u), nodeCard(slot = 8u, tile = 6u))
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(), slots = 10u, nodes = nodes)))

            val tiles = device.connectedState().tiles

            assertEquals(10, tiles.size)
            assertEquals(nodes[0], tiles[0])
            assertEquals(nodes[1], tiles[6])
            assertEquals(8, tiles.count { it == null })
        }

    @Test
    fun `device view model shows picked node when tile is tapped`() =
        runTest(dispatcher) {
            val nodes = listOf(nodeCard(slot = 0u), nodeCard(slot = 3u))
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(), slots = 14u, nodes = nodes)))

            device.pickTile(3u)
            advanceUntilIdle()

            assertEquals(nodes[1], device.connectedState().picked)
        }

    @Test
    fun `device view model keeps pick when models update`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(), slots = 14u, nodes = listOf(nodeCard(3u)))))
            device.pickTile(3u)
            advanceUntilIdle()

            val later = nodeCard(3u, sightings = 312UL)
            models.value = connected(deviceModel(bridge = bridgeCard(), slots = 14u, nodes = listOf(later)))
            advanceUntilIdle()

            // The pick is the slot, so the card shown is the latest model's.
            assertEquals(later, device.connectedState().picked)
        }

    @Test
    fun `device view model sends power cycle only when confirmed`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(), slots = 14u, nodes = listOf(nodeCard(3u)))))
            device.pickTile(3u)
            advanceUntilIdle()

            device.powerCycle()
            advanceUntilIdle()
            verify(core, never()).send(any())
            assertEquals(Confirming.PowerCycle("N4"), device.connectedState().confirming)
            device.confirmPowerCycle()
            advanceUntilIdle()

            sent(DeviceIntent.PowerCycle(3u))
            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model drops power cycle confirmation when node becomes locked`() =
        runTest(dispatcher) {
            val unlocked = connected(deviceModel(bridge = bridgeCard(), slots = 14u, nodes = listOf(nodeCard(3u))))
            val lock = TextLine("capture running", Tone.HINT)
            val locked = connected(deviceModel(bridge = bridgeCard(), slots = 14u, nodes = listOf(nodeCard(3u, powerCycleLock = lock))))
            val device = viewModel(unlocked)
            device.pickTile(3u)
            device.powerCycle()
            advanceUntilIdle()
            assertEquals(Confirming.PowerCycle("N4"), device.connectedState().confirming)

            models.value = locked
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)

            models.value = unlocked
            advanceUntilIdle()
            device.powerCycle()
            advanceUntilIdle()
            models.value = locked
            // YES lands before the ViewModel collects the lock, so the tap reads the lock itself.
            device.confirmPowerCycle()
            advanceUntilIdle()

            verify(core, never()).send(WartuiIntent.Device(DeviceIntent.PowerCycle(3u)))
            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model shows no receiver card when model has none`() =
        runTest(dispatcher) {
            val device = viewModel(connected(deviceModel(bridge = bridgeCard(), receiver = null)))

            assertNull(device.connectedState().receiver)
        }

    @Test
    fun `device view model hides simulate when build is release`() =
        runTest(dispatcher) {
            val device = viewModel(debug = false)

            assertFalse(device.findingState().showSimulate)
        }

    @Test
    fun `device view model asks for bluetooth then location before finding when never asked`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked)
            requestGrants(AppPermission.Bluetooth) { it.copy(bluetooth = Grant.Granted) }
            requestGrants(AppPermission.Location) { it.copy(location = Grant.Granted) }
            val device = viewModel()

            device.find()
            advanceUntilIdle()
            // One message at a time.
            assertTrue(bluetooth.explaining.value)
            assertFalse(location.explaining.value)
            bluetooth.proceed()
            advanceUntilIdle()
            assertTrue(location.explaining.value)
            verify(core, never()).send(any())
            location.proceed()
            advanceUntilIdle()

            inOrder(gate, core) {
                verifyBlocking(gate) { request(AppPermission.Bluetooth) }
                verifyBlocking(gate) { request(AppPermission.Location) }
                verify(core).send(WartuiIntent.Device(DeviceIntent.FindBridges))
            }
        }

    @Test
    fun `device view model asks no location when bluetooth is refused`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked)
            requestGrants(AppPermission.Bluetooth) { it.copy(bluetooth = Grant.Denied) }
            val device = viewModel()

            device.find()
            advanceUntilIdle()
            bluetooth.proceed()
            advanceUntilIdle()

            // No search runs without Bluetooth, so location would be asked for nothing.
            assertFalse(location.explaining.value)
            sentAlone(DeviceIntent.FindBridges)
        }

    @Test
    fun `device view model says why location is asked when a device is picked`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.NotAsked, Grant.NotAsked)
            val device = viewModel()

            device.pick("44:C0")
            advanceUntilIdle()
            assertTrue(location.explaining.value)
            location.noThanks()
            advanceUntilIdle()

            // NO THANKS holds nothing back: the radio's refusal comes back as the problem.
            sentAlone(DeviceIntent.Connect("44:C0"))
            verify(skipped).skip(AppPermission.Location)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model says why location is asked when try again is tapped over bluetooth`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.NotAsked, Grant.NotAsked)
            val connect = connectModel(problem = problem(Remedy.RETRY, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.TryAgain)
            advanceUntilIdle()
            assertTrue(location.explaining.value)
            location.dismissed()
            advanceUntilIdle()

            sentAlone(DeviceIntent.Connect("44:C0"))
        }

    @Test
    fun `device view model asks nothing when connect is tapped on usb`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked)
            port.value = pluggedIn()
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel()

            device.connectUsb()
            advanceUntilIdle()

            assertFalse(bluetooth.explaining.value || location.explaining.value)
            sentAlone(DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model sends one retry when allow precise location is granted from the prompt`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.Denied, Grant.NotAsked, approximate = true)
            requestGrants(AppPermission.Location) { it.copy(location = Grant.Granted, approximate = false) }
            val connect = connectModel(problem = problem(Remedy.GRANT_LOCATION, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            assertEquals(listOf(RemedyButton.AllowLocation), device.findingState().problem?.buttons)
            device.remedy(RemedyButton.AllowLocation)
            advanceUntilIdle()

            // The button names the permission and the problem's line says why, so no message.
            assertFalse(location.explaining.value)
            sentAlone(DeviceIntent.Connect("44:C0"))
        }

    @Test
    fun `device view model opens app settings when allow precise location is tapped and it is refused for good`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.DeniedForGood, Grant.NotAsked)
            val device = viewModel(finding(deviceModel(connect = connectModel(problem = problem(Remedy.GRANT_LOCATION)))))

            device.remedy(RemedyButton.AllowLocation)
            advanceUntilIdle()
            verify(screens).appSettings()
            verifyBlocking(gate, never()) { request(any()) }

            // The operator comes back from Android's settings with the grant.
            permissions.value = permissions.value.copy(location = Grant.Granted)
            advanceUntilIdle()
            sentAlone(DeviceIntent.FindBridges)
        }

    @Test
    fun `device view model does not try again when location is granted and problem asks for bluetooth`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Denied, Grant.Denied, Grant.NotAsked)
            viewModel(finding(deviceModel(connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH)))))

            permissions.value = permissions.value.copy(location = Grant.Granted)
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model opens location settings and offers try again when location is off`() =
        runTest(dispatcher) {
            val connect = connectModel(problem = problem(Remedy.TURN_LOCATION_ON, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            assertEquals(listOf(RemedyButton.TurnOnLocation, RemedyButton.TryAgain), device.findingState().problem?.buttons)
            device.remedy(RemedyButton.TurnOnLocation)
            advanceUntilIdle()
            verify(screens).locationSettings()
            verify(core, never()).send(any())

            device.remedy(RemedyButton.TryAgain)
            advanceUntilIdle()
            sentAlone(DeviceIntent.Connect("44:C0"))
        }

    @Test
    fun `device view model locks allow precise location and not turn on location when a retry counts down`() =
        runTest(dispatcher) {
            val connect = connectModel(problem = problem(Remedy.GRANT_LOCATION), retryInS = 22u)
            val shown = viewModel(finding(deviceModel(connect = connect))).findingState().problem

            assertFalse(shown?.enables(RemedyButton.AllowLocation) ?: true)
            // It only opens a system screen.
            assertTrue(shown?.enables(RemedyButton.TurnOnLocation) == true)
        }

    @Test
    fun `device view model asks nothing when simulate is tapped`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked)
            val device = viewModel()

            device.simulate()
            advanceUntilIdle()

            sent(DeviceIntent.Simulate(14u))
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model offers no connect when a device is linked and its link is down`() =
        runTest(dispatcher) {
            // The core refuses a Connect while a device is linked, even as its link retries.
            val down = TextLine("link down: the device disconnected", Tone.FAULT)
            val model =
                appModel(
                    stage = Stage.IDLE,
                    link = LinkModel(LinkOver.BLUETOOTH, up = false, line = down),
                    device = deviceModel(bridge = bridgeCard()),
                )
            val device = viewModel(model)

            device.connectedState()
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING", "STOPPING"])
    fun `device view model offers no device and no disconnect when a capture runs with none`(stage: Stage) =
        runTest(dispatcher) {
            // Everything that would offer a connect: a device heard, a problem and one on the port.
            port.value = pluggedIn()
            val nearby = listOf(NearbyBridge("wartui 44:C0", "44:C0", remembered = true))
            val connect = connectModel(nearby = nearby, problem = problem(Remedy.RETRY, bridge = "44:C0"))
            val outcome = updateOutcome()
            val held = deviceModel(connect = connect, update = update(outcome = outcome))

            val device = viewModel(appModel(stage = stage, device = held))

            assertEquals(DeviceUiState.ScanningAlone(outcome), device.uiState.value)
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING", "STOPPING", "SUMMARY"])
    fun `device view model keeps the device's screen when a capture has one`(stage: Stage) =
        runTest(dispatcher) {
            val card = bridgeCard()

            assertEquals(card, viewModel(connected(deviceModel(bridge = card), stage)).connectedState().card)
        }

    @Test
    fun `device view model finds and connects at the summary when the capture had no device`() =
        runTest(dispatcher) {
            port.value = pluggedIn()
            whenever { usb.connect() }.thenReturn(true)
            val nearby = listOf(NearbyBridge("wartui 44:C0", "44:C0", remembered = true))
            val device = viewModel(appModel(stage = Stage.SUMMARY, device = deviceModel(connect = connectModel(nearby = nearby))))

            val state = device.findingState()
            assertEquals(nearby, state.nearby)
            assertEquals(UsbRow.Plugged(refused = false, locked = false), state.usb)
            assertTrue(state.showSimulate)
            assertFalse(state.locked)

            device.find()
            advanceUntilIdle()
            sent(DeviceIntent.FindBridges)
            device.pick("44:C0")
            advanceUntilIdle()
            sent(DeviceIntent.Connect("44:C0"))
            device.connectUsb()
            advanceUntilIdle()
            sent(DeviceIntent.ConnectUsb)
            device.simulate()
            advanceUntilIdle()
            sent(DeviceIntent.Simulate(14u))
        }

    @Test
    fun `device view model updates an incompatible device at the summary when the capture had no device`() =
        runTest(dispatcher) {
            val offer = updateOffer()
            val connect = connectModel(problem = problem(Remedy.UPDATE_BRIDGE, bridge = "44:C0"))
            val held = deviceModel(connect = connect, update = update(offer = offer))
            val device = viewModel(appModel(stage = Stage.SUMMARY, device = held))
            assertEquals(offer, device.findingState().problem?.update)

            device.remedy(RemedyButton.Update)
            advanceUntilIdle()
            assertEquals(Confirming.Update(offer.lines, offer.warning), device.findingState().confirming)
            device.confirmUpdate()
            advanceUntilIdle()

            sentAlone(DeviceIntent.Update)
        }

    @ParameterizedTest
    @CsvSource("GRANT_BLUETOOTH", "GRANT_LOCATION")
    fun `device view model does not try again when a capture with no device asked for the grant`(remedy: Remedy) =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked)
            // The problem holds from before the scan, whose START then asked for both grants.
            val connect = connectModel(problem = problem(remedy, bridge = "44:C0"))
            viewModel(appModel(stage = Stage.SCANNING, device = deviceModel(connect = connect)))

            permissions.value = bluetoothGranted()
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @ParameterizedTest
    @CsvSource("GRANT_BLUETOOTH, Allow", "GRANT_LOCATION, AllowLocation")
    fun `device view model drops a grant when it is learnt on another tab`(
        remedy: Remedy,
        button: RemedyButton,
    ) = runTest(dispatcher) {
        permissions.value = PermissionState(Grant.Denied, Grant.Denied, Grant.NotAsked)
        // The launch connect's problem, which the core keeps after CANCEL.
        val connect = connectModel(problem = problem(remedy, bridge = "44:C0"))
        val device = viewModel(finding(deviceModel(connect = connect)), selected = false)

        permissions.value = bluetoothGranted()
        advanceUntilIdle()
        verify(core, never()).send(any())

        // Dropped, not queued: opening the tab connects nothing, and still offers ALLOW.
        device.tabSelected(true)
        advanceUntilIdle()
        verify(core, never()).send(any())
        assertEquals(listOf(button), device.findingState().problem?.buttons)

        device.remedy(button)
        advanceUntilIdle()

        sentAlone(DeviceIntent.Connect("44:C0"))
        verifyBlocking(gate, never()) { request(any()) }
    }

    private fun pluggedIn(
        granted: Boolean = true,
        refused: Boolean = false,
        asking: Boolean = false,
    ) = UsbState.Plugged(granted, refused, asking)

    private val usbProblem = problem(Remedy.RETRY, over = LinkOver.USB)

    @Test
    fun `device view model shows usb row when a bridge is plugged`() =
        runTest(dispatcher) {
            val device = viewModel()
            assertNull(device.findingState().usb)

            // Plugged in while the tab shows, with no refresh.
            port.value = pluggedIn()
            advanceUntilIdle()
            assertEquals(UsbRow.Plugged(refused = false, locked = false), device.findingState().usb)

            models.value = appModel(stage = Stage.CONNECTING)
            advanceUntilIdle()
            assertEquals(UsbRow.Plugged(refused = false, locked = false), device.connectingState().usb)
        }

    @Test
    fun `device view model draws each usb state when the port changes`() =
        runTest(dispatcher) {
            val device = viewModel()
            val rows =
                mapOf(
                    pluggedIn(granted = false, refused = true) to UsbRow.Plugged(refused = true, locked = false),
                    UsbState.Attached to UsbRow.Plugged(refused = false, locked = false),
                    UsbState.Several to UsbRow.Several,
                    UsbState.Failed(UsbFailure.DeviceRefused, "why") to UsbRow.Failed(UsbFailure.DeviceRefused, "why"),
                    UsbState.Absent to null,
                )

            for ((state, row) in rows) {
                port.value = state
                advanceUntilIdle()
                assertEquals(row, device.findingState().usb, "$state")
            }
        }

    @Test
    fun `device view model locks connect when usb permission is being asked`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false, asking = true)
            val device = viewModel(finding(deviceModel(connect = connectModel(problem = usbProblem))))

            assertEquals(UsbRow.Plugged(refused = false, locked = true), device.findingState().usb)
            assertFalse(device.findingState().problem?.enables(RemedyButton.TryAgain) ?: true)
        }

    @Test
    fun `device view model sends connect usb when gate connects`() =
        runTest(dispatcher) {
            port.value = pluggedIn()
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel()

            device.connectUsb()
            advanceUntilIdle()

            sent(DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model sends nothing when gate does not connect`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false)
            whenever { usb.connect() }.thenReturn(false)
            val device = viewModel()

            device.connectUsb()
            advanceUntilIdle()

            verifyBlocking(usb) { connect() }
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends one connect usb when connect is tapped twice`() =
        runTest(dispatcher) {
            port.value = pluggedIn()
            val answer = CompletableDeferred<Boolean>()
            whenever { usb.connect() }.doSuspendableAnswer { answer.await() }
            val device = viewModel()

            device.connectUsb()
            advanceUntilIdle()
            device.connectUsb()
            answer.complete(true)
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.ConnectUsb))
        }

    /** Connecting over Bluetooth, as at launch to the device the settings remember. */
    private fun connectingOverBluetooth(device: DeviceModel = deviceModel()) =
        appModel(stage = Stage.CONNECTING, link = link(LinkOver.BLUETOOTH, up = false), device = device)

    /** The [intents] were sent in this order, and nothing else was. */
    private fun sentInOrder(vararg intents: DeviceIntent) {
        val order = inOrder(core)
        for (intent in intents) order.verify(core).send(WartuiIntent.Device(intent))
        verify(core, times(intents.size)).send(any())
    }

    @ParameterizedTest
    @MethodSource("oneDeviceOnPort")
    fun `device view model stops the bluetooth connect before the usb one when one device is on the port`(state: UsbState) =
        runTest(dispatcher) {
            port.value = state
            val answer = CompletableDeferred<Boolean>()
            whenever { usb.connect() }.doSuspendableAnswer { answer.await() }
            val device = viewModel(connectingOverBluetooth())

            device.connectUsb()
            advanceUntilIdle()
            // Android's dialog is up. A Bluetooth connect that finished behind it would keep the link.
            sentAlone(DeviceIntent.Disconnect)

            models.value = appModel()
            answer.complete(true)
            advanceUntilIdle()
            sentInOrder(DeviceIntent.Disconnect, DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model sends disconnect alone when usb is refused while connecting over bluetooth`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false)
            whenever { usb.connect() }.thenReturn(false)
            val device = viewModel(connectingOverBluetooth())

            device.connectUsb()
            advanceUntilIdle()

            verifyBlocking(usb) { connect() }
            sentAlone(DeviceIntent.Disconnect)
        }

    @Test
    fun `device view model sends one disconnect when connect is tapped again while usb is being asked`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false)
            val answer = CompletableDeferred<Boolean>()
            whenever { usb.connect() }.doSuspendableAnswer { answer.await() }
            val device = viewModel(connectingOverBluetooth())

            device.connectUsb()
            advanceUntilIdle()
            device.connectUsb()
            advanceUntilIdle()
            sentAlone(DeviceIntent.Disconnect)

            answer.complete(true)
            advanceUntilIdle()
            sentInOrder(DeviceIntent.Disconnect, DeviceIntent.ConnectUsb)
            verifyBlocking(usb, times(1)) { connect() }
        }

    @Test
    fun `device view model stops the bluetooth connect when a usb problem is retried`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false, refused = true)
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel(connectingOverBluetooth(deviceModel(connect = connectModel(problem = usbProblem))))

            device.remedy(RemedyButton.TryAgain)
            advanceUntilIdle()

            sentInOrder(DeviceIntent.Disconnect, DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model sends connect usb alone when no other connect is under way`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false)
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel()

            device.connectUsb()
            advanceUntilIdle()

            sentAlone(DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model sends connect usb alone when already connecting over usb`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false)
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel(appModel(stage = Stage.CONNECTING, link = link(LinkOver.USB, up = false)))

            device.connectUsb()
            advanceUntilIdle()

            sentAlone(DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model sends connect usb alone when the port is attached while connecting over bluetooth`() =
        runTest(dispatcher) {
            // Nothing is asked, and the core swaps the link being opened in one step.
            port.value = UsbState.Attached
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel(connectingOverBluetooth())

            device.connectUsb()
            advanceUntilIdle()

            sentAlone(DeviceIntent.ConnectUsb)
        }

    @ParameterizedTest
    @MethodSource("noOneDeviceOnPort")
    fun `device view model leaves the bluetooth connect alone when the port has no one device`(state: UsbState) =
        runTest(dispatcher) {
            port.value = state
            whenever { usb.connect() }.thenReturn(false)
            val device = viewModel(connectingOverBluetooth())

            device.connectUsb()
            advanceUntilIdle()

            verifyBlocking(usb) { connect() }
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends no disconnect when connect is tapped with a device connected over bluetooth`() =
        runTest(dispatcher) {
            // The tap can come just as the Bluetooth connect finishes. The core refuses the intent.
            port.value = pluggedIn(granted = false)
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel(connected(deviceModel(bridge = bridgeCard())))

            device.connectUsb()
            advanceUntilIdle()

            sentAlone(DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model retries over usb when problem is a usb one`() =
        runTest(dispatcher) {
            port.value = pluggedIn()
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel(finding(deviceModel(connect = connectModel(problem = usbProblem))))

            device.remedy(RemedyButton.TryAgain)
            advanceUntilIdle()

            sent(DeviceIntent.ConnectUsb)
            verify(core, times(1)).send(any())
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model sends connect usb when usb problem is retried with nothing plugged in`() =
        runTest(dispatcher) {
            // The core's own notice, that no device is on the port, answers the tap.
            val device = viewModel(finding(deviceModel(connect = connectModel(problem = usbProblem))))

            device.remedy(RemedyButton.TryAgain)
            advanceUntilIdle()

            sent(DeviceIntent.ConnectUsb)
            verifyBlocking(usb, never()) { connect() }
        }

    @Test
    fun `device view model keeps try again on finding when a usb problem names no device`() =
        runTest(dispatcher) {
            val device = viewModel(finding(deviceModel(connect = connectModel(problem = usbProblem))))

            assertEquals(listOf(RemedyButton.TryAgain), device.findingState().problem?.buttons)
        }

    @Test
    fun `device view model does not lock a usb retry when a scan start is held`() =
        runTest(dispatcher) {
            val held = deviceModel(connect = connectModel(problem = usbProblem, retryInS = 22u))
            val device = viewModel(finding(held))

            assertTrue(device.findingState().locked)
            assertNull(device.findingState().problem?.retryInS)
            assertTrue(device.findingState().problem?.enables(RemedyButton.TryAgain) == true)

            models.value = appModel(stage = Stage.CONNECTING, device = held)
            advanceUntilIdle()
            assertNull(device.connectingState().problem?.retryInS)
            assertTrue(device.connectingState().problem?.enables(RemedyButton.TryAgain) == true)
        }

    /** The app core's link over [kind], up unless a test says not. */
    private fun link(
        kind: LinkOver,
        up: Boolean = true,
    ) = LinkModel(kind, up, TextLine(if (up) "44:C0 up" else "link down", Tone.TEXT))

    /** A device linked over USB whose cable was pulled, with a capture running. */
    private fun droppedOverUsb() =
        appModel(stage = Stage.SCANNING, link = link(LinkOver.USB, up = false), device = deviceModel(bridge = bridgeCard()))

    private fun sentAlone(intent: DeviceIntent) {
        sent(intent)
        verify(core, times(1)).send(any())
    }

    @Test
    fun `device view model hides usb row when the link being opened is usb and the port is attached`() =
        runTest(dispatcher) {
            port.value = UsbState.Attached
            val device = viewModel(appModel(stage = Stage.CONNECTING, link = link(LinkOver.USB, up = false)))

            assertNull(device.connectingState().usb)

            // Any other state is news of the port that the link being opened needs.
            port.value = pluggedIn(granted = false, refused = true)
            advanceUntilIdle()
            assertEquals(UsbRow.Plugged(refused = true, locked = false), device.connectingState().usb)
        }

    @Test
    fun `device view model shows usb row when the link being opened is bluetooth and the port is attached`() =
        runTest(dispatcher) {
            port.value = UsbState.Attached
            val device = viewModel(appModel(stage = Stage.CONNECTING, link = link(LinkOver.BLUETOOTH, up = false)))

            assertEquals(UsbRow.Plugged(refused = false, locked = false), device.connectingState().usb)
        }

    @Test
    fun `device view model shows usb row on connected when a usb reattach failed`() =
        runTest(dispatcher) {
            port.value = UsbState.Failed(UsbFailure.CouldNotOpen, null)
            val device = viewModel(droppedOverUsb())

            assertEquals(UsbRow.Failed(UsbFailure.CouldNotOpen, null), device.connectedState().usb)
        }

    @Test
    fun `device view model shows no usb row on connected when port is attached or empty or link is bluetooth`() =
        runTest(dispatcher) {
            val device = viewModel(droppedOverUsb())
            for (state in listOf(UsbState.Attached, UsbState.Absent)) {
                port.value = state
                advanceUntilIdle()
                assertNull(device.connectedState().usb, "$state")
            }

            port.value = UsbState.Failed(UsbFailure.CouldNotOpen, null)
            models.value = connected(deviceModel(bridge = bridgeCard()))
            advanceUntilIdle()
            assertNull(device.connectedState().usb)
        }

    @Test
    fun `device view model attaches and sends nothing when connect is tapped with a usb link down`() =
        runTest(dispatcher) {
            // The link finds the port itself, and the core would answer the intent with a notice.
            port.value = pluggedIn(granted = false, refused = true)
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel(droppedOverUsb())

            device.connectUsb()
            advanceUntilIdle()

            verifyBlocking(usb) { connect() }
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends connect usb when the usb link closed during the connect`() =
        runTest(dispatcher) {
            port.value = pluggedIn(granted = false)
            val attached = CompletableDeferred<Boolean>()
            whenever { usb.connect() }.doSuspendableAnswer { attached.await() }
            val device = viewModel(droppedOverUsb())

            device.connectUsb()
            advanceUntilIdle()
            models.value = appModel()
            attached.complete(true)
            advanceUntilIdle()

            sentAlone(DeviceIntent.ConnectUsb)
        }

    /**
     * The operator taps CONNECT on USB, then [tap] while Android's dialog is up, then accepts. The
     * link being opened is USB, so CONNECT sends no disconnect of its own.
     */
    private fun TestScope.tapDuringUsbConnect(tap: DeviceViewModel.() -> Unit) {
        port.value = pluggedIn(granted = false)
        val attached = CompletableDeferred<Boolean>()
        whenever { usb.connect() }.doSuspendableAnswer { attached.await() }
        val device = viewModel(appModel(stage = Stage.CONNECTING, link = link(LinkOver.USB, up = false)))
        device.connectUsb()
        advanceUntilIdle()

        device.tap()
        advanceUntilIdle()
        attached.complete(true)
        advanceUntilIdle()
    }

    @Test
    fun `device view model sends disconnect alone when cancel is tapped during a usb connect`() =
        runTest(dispatcher) {
            tapDuringUsbConnect { cancel() }

            sentAlone(DeviceIntent.Disconnect)
        }

    @Test
    fun `device view model sends disconnect alone when disconnect is tapped during a usb connect`() =
        runTest(dispatcher) {
            tapDuringUsbConnect { disconnect() }

            sentAlone(DeviceIntent.Disconnect)
        }

    @Test
    fun `device view model sends find devices alone when tapped during a usb connect`() =
        runTest(dispatcher) {
            tapDuringUsbConnect { find() }

            sentAlone(DeviceIntent.FindBridges)
        }

    @Test
    fun `device view model sends connect alone when a device is picked during a usb connect`() =
        runTest(dispatcher) {
            tapDuringUsbConnect { pick("44:C0") }

            sentAlone(DeviceIntent.Connect("44:C0"))
        }

    @Test
    fun `device view model sends simulate alone when tapped during a usb connect`() =
        runTest(dispatcher) {
            tapDuringUsbConnect { simulate() }

            sentAlone(DeviceIntent.Simulate(14u))
        }

    @Test
    fun `device view model sends one find devices when tapped again during a held request`() =
        runTest(dispatcher) {
            // A USB dialog lost out of sight holds the request back, so the operator taps again.
            // Each tap gives up the request held, so its message shows again and is answered again.
            bluetoothReads(Grant.NotAsked)
            val answer = CompletableDeferred<Grant>()
            whenever { gate.request(AppPermission.Bluetooth) }.doSuspendableAnswer { answer.await() }
            val device = viewModel()

            repeat(3) {
                device.find()
                advanceUntilIdle()
                bluetooth.proceed()
                advanceUntilIdle()
            }
            answer.complete(Grant.Granted)
            advanceUntilIdle()

            sentAlone(DeviceIntent.FindBridges)
        }

    @Test
    fun `device view model sends connect usb alone when tapped during a held bluetooth request`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            port.value = pluggedIn()
            val answer = CompletableDeferred<Grant>()
            whenever { gate.request(AppPermission.Bluetooth) }.doSuspendableAnswer { answer.await() }
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel()

            device.find()
            advanceUntilIdle()
            bluetooth.proceed()
            advanceUntilIdle()
            device.connectUsb()
            advanceUntilIdle()
            answer.complete(Grant.Granted)
            advanceUntilIdle()

            sentAlone(DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model does not retry over bluetooth when it is granted during a usb connect`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Denied)
            port.value = pluggedIn(granted = false)
            val attached = CompletableDeferred<Boolean>()
            whenever { usb.connect() }.doSuspendableAnswer { attached.await() }
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.connectUsb()
            advanceUntilIdle()
            permissions.value = bluetoothGranted()
            advanceUntilIdle()
            verify(core, never()).send(any())
            attached.complete(true)
            advanceUntilIdle()

            sentAlone(DeviceIntent.ConnectUsb)
        }

    @Test
    fun `device view model retries once when the grant shows before allow bluetooth is answered`() =
        runTest(dispatcher) {
            // The gate's state turns before its request returns, with ALLOW BLUETOOTH still waiting.
            bluetoothReads(Grant.Denied)
            val answer = CompletableDeferred<Grant>()
            whenever { gate.request(AppPermission.Bluetooth) }.doSuspendableAnswer { answer.await() }
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.Allow)
            advanceUntilIdle()
            permissions.value = bluetoothGranted()
            advanceUntilIdle()
            sentAlone(DeviceIntent.Connect("44:C0"))
            answer.complete(Grant.Granted)
            advanceUntilIdle()

            sentAlone(DeviceIntent.Connect("44:C0"))
        }

    @Test
    fun `device view model sends find devices alone when its request clears a grant problem`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            val answer = CompletableDeferred<Grant>()
            whenever { gate.request(AppPermission.Bluetooth) }.doSuspendableAnswer { answer.await() }
            val connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.find()
            advanceUntilIdle()
            bluetooth.proceed()
            advanceUntilIdle()
            permissions.value = bluetoothGranted()
            advanceUntilIdle()
            answer.complete(Grant.Granted)
            advanceUntilIdle()

            sentAlone(DeviceIntent.FindBridges)
        }

    @Test
    fun `device view model says why and sends nothing when find is tapped and bluetooth was never asked`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            val device = viewModel()

            device.find()
            advanceUntilIdle()

            // The survey needs the grant, so it waits for the message's answer.
            assertTrue(bluetooth.explaining.value)
            verify(core, never()).send(any())
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model sends find devices and asks nothing when bluetooth message is answered no thanks`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            bluetoothSkipHolds()
            val device = viewModel()

            device.find()
            advanceUntilIdle()
            bluetooth.noThanks()
            advanceUntilIdle()

            // The radio's refusal comes back as the model's problem, which offers ALLOW BLUETOOTH.
            sentAlone(DeviceIntent.FindBridges)
            verify(skipped).skip(AppPermission.Bluetooth)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model sends connect and asks nothing when bluetooth message is answered no thanks on a pick`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            bluetoothSkipHolds()
            val device = viewModel()

            device.pick("44:C0")
            advanceUntilIdle()
            assertTrue(bluetooth.explaining.value)
            bluetooth.noThanks()
            advanceUntilIdle()

            sentAlone(DeviceIntent.Connect("44:C0"))
            verify(skipped).skip(AppPermission.Bluetooth)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model retries and asks nothing when bluetooth message is answered no thanks on try again`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            bluetoothSkipHolds()
            val connect = connectModel(problem = problem(Remedy.RETRY, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            device.remedy(RemedyButton.TryAgain)
            advanceUntilIdle()
            assertTrue(bluetooth.explaining.value)
            bluetooth.noThanks()
            advanceUntilIdle()

            sentAlone(DeviceIntent.Connect("44:C0"))
            verify(skipped).skip(AppPermission.Bluetooth)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model sends find devices and says why again when bluetooth message is dismissed`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            val device = viewModel()

            device.find()
            advanceUntilIdle()
            bluetooth.dismissed()
            advanceUntilIdle()

            sentAlone(DeviceIntent.FindBridges)
            verify(skipped, never()).skip(any())
            verifyBlocking(gate, never()) { request(any()) }

            // A stray swipe silences nothing: the next FIND DEVICES says why again.
            device.find()
            advanceUntilIdle()

            assertTrue(bluetooth.explaining.value)
        }

    @Test
    fun `device view model asks android directly when allow bluetooth is tapped after no thanks`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            bluetoothSkipHolds()
            whenever { gate.request(AppPermission.Bluetooth) }.thenReturn(Grant.Denied)
            val device = viewModel()
            device.find()
            advanceUntilIdle()
            bluetooth.noThanks()
            advanceUntilIdle()
            // The radio refused the survey, and the model offers ALLOW BLUETOOTH.
            models.value = finding(deviceModel(connect = connectModel(problem = problem(Remedy.GRANT_BLUETOOTH))))
            advanceUntilIdle()

            device.remedy(RemedyButton.Allow)
            advanceUntilIdle()

            // The button names the permission and the problem's line says why, so no message.
            assertFalse(bluetooth.explaining.value)
            verifyBlocking(gate, times(1)) { request(AppPermission.Bluetooth) }
        }

    @Test
    fun `device view model closes bluetooth message and sends connect usb alone when usb is connected`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.NotAsked)
            port.value = pluggedIn()
            whenever { usb.connect() }.thenReturn(true)
            val device = viewModel()
            device.find()
            advanceUntilIdle()
            assertTrue(bluetooth.explaining.value)

            device.connectUsb()
            advanceUntilIdle()

            assertFalse(bluetooth.explaining.value)
            sentAlone(DeviceIntent.ConnectUsb)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model asks again when find is tapped while the last ask is still closing`() =
        runTest(dispatcher) {
            // A USB dialog lost out of sight holds the request back, so the operator taps again.
            // The given-up request takes a while to close, holding the prompter past the new tap.
            bluetoothReads(Grant.NotAsked)
            val answer = CompletableDeferred<Grant>()
            whenever { gate.request(AppPermission.Bluetooth) }.doSuspendableAnswer {
                try {
                    answer.await()
                } finally {
                    withContext(NonCancellable) { delay(1) }
                }
            }
            val device = viewModel()
            device.find()
            advanceUntilIdle()
            bluetooth.proceed()
            advanceUntilIdle()

            device.find()
            advanceUntilIdle()

            // The survey needs the grant, so the new tap says why again rather than going unasked.
            assertTrue(bluetooth.explaining.value)
            verify(core, never()).send(any())
        }

    /** The model's UPDATE: [offer], [running] and [outcome], each absent unless a test gives it. */
    private fun update(
        offer: UpdateOffer? = null,
        running: UpdateRunning? = null,
        outcome: UpdateOutcome? = null,
    ) = UpdateModel(offer, running, outcome)

    /** A device connected and idle, with [update] as the model's UPDATE. */
    private fun offering(
        update: UpdateModel,
        stage: Stage = Stage.IDLE,
    ) = connected(deviceModel(bridge = bridgeCard(), update = update), stage)

    private val captureRuns = TextLine("a capture runs", Tone.HINT)

    private val installing = TextLine("the device is installing its new firmware: the update runs to its end", Tone.HINT)

    @Test
    fun `device view model shows update offer and its lock when model gives them`() =
        runTest(dispatcher) {
            val offer = updateOffer()
            val device = viewModel(offering(update(offer = offer)))
            assertEquals(offer, device.connectedState().update.offer)

            val locked = updateOffer(lock = captureRuns)
            models.value = offering(update(offer = locked), Stage.SCANNING)
            advanceUntilIdle()
            assertEquals(
                captureRuns,
                device
                    .connectedState()
                    .update.offer
                    ?.lock,
            )
        }

    @Test
    fun `device view model opens update confirmation and sends nothing when update is tapped`() =
        runTest(dispatcher) {
            val offer = updateOffer()
            val device = viewModel(offering(update(offer = offer)))

            device.update()
            advanceUntilIdle()

            assertEquals(Confirming.Update(offer.lines, offer.warning), device.connectedState().confirming)
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model opens no update confirmation when offer is locked`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(offer = updateOffer(lock = captureRuns)), Stage.SCANNING))

            device.update()
            advanceUntilIdle()

            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model drops update confirmation when offer goes or locks`() =
        runTest(dispatcher) {
            val open = offering(update(offer = updateOffer()))
            val device = viewModel(open)
            device.update()
            advanceUntilIdle()

            models.value = offering(update())
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)

            models.value = open
            advanceUntilIdle()
            device.update()
            advanceUntilIdle()
            models.value = offering(update(offer = updateOffer(lock = captureRuns)), Stage.SCANNING)
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model drops update confirmation when stage changes`() =
        runTest(dispatcher) {
            // The collector may see no device, then a device held, and never the connect between.
            val connect = connectModel(problem = problem(Remedy.UPDATE_BRIDGE, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect, update = update(offer = updateOffer()))))
            device.update()
            advanceUntilIdle()
            assertInstanceOf(Confirming.Update::class.java, device.findingState().confirming)

            models.value = offering(update(offer = updateOffer()))
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)

            device.confirmUpdate()
            advanceUntilIdle()
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends one update when confirm is tapped twice`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(offer = updateOffer())))

            device.update()
            device.confirmUpdate()
            device.confirmUpdate()
            advanceUntilIdle()

            verify(core, times(1)).send(WartuiIntent.Device(DeviceIntent.Update))
            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model sends no update when offer locks before confirm`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(offer = updateOffer())))
            device.update()
            advanceUntilIdle()

            models.value = offering(update(offer = updateOffer(lock = captureRuns)), Stage.SCANNING)
            // YES lands before the ViewModel collects the lock, so the tap reads the lock itself.
            device.confirmUpdate()
            advanceUntilIdle()

            verify(core, never()).send(any())
        }

    @Test
    fun `device view model asks for notifications when update is confirmed and never asked`() =
        runTest(dispatcher) {
            whenever { gate.request(AppPermission.Notifications) }.thenReturn(Grant.Granted)
            val device = viewModel(offering(update(offer = updateOffer())))

            device.update()
            device.confirmUpdate()
            advanceUntilIdle()
            notifications.proceed()
            advanceUntilIdle()

            sent(DeviceIntent.Update)
            verifyBlocking(gate) { request(AppPermission.Notifications) }
        }

    @Test
    fun `device view model sends update and asks no notifications when operator answers no thanks`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(offer = updateOffer())))

            device.update()
            device.confirmUpdate()
            advanceUntilIdle()
            notifications.noThanks()
            advanceUntilIdle()

            sent(DeviceIntent.Update)
            verify(skipped).skip(AppPermission.Notifications)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model asks no notifications when update is confirmed and grant was answered`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.NotAsked, Grant.Denied)
            val device = viewModel(offering(update(offer = updateOffer())))

            device.update()
            device.confirmUpdate()
            advanceUntilIdle()

            sent(DeviceIntent.Update)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model asks no notifications when confirm is refused because offer has gone`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(offer = updateOffer())))
            device.update()
            advanceUntilIdle()

            models.value = offering(update())
            // YES lands before the ViewModel collects the change, so the tap reads the offer itself.
            device.confirmUpdate()
            advanceUntilIdle()

            verify(core, never()).send(any())
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `device view model sends stop update only when confirmed`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(running = updateRunning()), Stage.UPDATING))

            device.stopUpdate()
            advanceUntilIdle()
            verify(core, never()).send(any())
            assertEquals(Confirming.StopUpdate, device.connectedState().confirming)
            device.confirmStopUpdate()
            advanceUntilIdle()

            sentAlone(DeviceIntent.StopUpdate)
            assertNull(device.connectedState().confirming)
        }

    @Test
    fun `device view model opens no stop confirmation when stop is locked`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(running = updateRunning(stopLock = installing)), Stage.UPDATING))

            device.stopUpdate()
            advanceUntilIdle()

            assertNull(device.connectedState().confirming)
            assertEquals(
                installing,
                device
                    .connectedState()
                    .update.running
                    ?.stopLock,
            )
        }

    @Test
    fun `device view model drops stop confirmation when stop locks or update ends`() =
        runTest(dispatcher) {
            val open = offering(update(running = updateRunning()), Stage.UPDATING)
            val device = viewModel(open)
            device.stopUpdate()
            advanceUntilIdle()

            models.value = offering(update(running = updateRunning(stopLock = installing)), Stage.UPDATING)
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)

            models.value = open
            advanceUntilIdle()
            device.stopUpdate()
            advanceUntilIdle()
            models.value = offering(update(outcome = updateOutcome()))
            advanceUntilIdle()
            assertNull(device.connectedState().confirming)

            // YES on a confirmation already gone sends nothing.
            device.confirmStopUpdate()
            advanceUntilIdle()
            verify(core, never()).send(any())
        }

    @Test
    fun `device view model sends dismiss update when dismiss is tapped`() =
        runTest(dispatcher) {
            val device = viewModel(offering(update(outcome = updateOutcome())))

            device.dismissUpdate()
            advanceUntilIdle()

            sentAlone(DeviceIntent.DismissUpdate)
        }

    @Test
    fun `device view model shows update outcome on every screen`() =
        runTest(dispatcher) {
            val outcome = updateOutcome()
            val device = viewModel(finding(deviceModel(update = update(outcome = outcome))))
            assertEquals(outcome, device.findingState().outcome)

            models.value = appModel(stage = Stage.CONNECTING, device = deviceModel(update = update(outcome = outcome)))
            advanceUntilIdle()
            assertEquals(outcome, device.connectingState().outcome)

            models.value = offering(update(outcome = outcome))
            advanceUntilIdle()
            assertEquals(outcome, device.connectedState().update.outcome)
        }

    @Test
    fun `device view model offers update on finding and opens its confirmation when device is incompatible`() =
        runTest(dispatcher) {
            val offer = updateOffer()
            val connect = connectModel(problem = problem(Remedy.UPDATE_BRIDGE, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect, update = update(offer = offer))))

            val problem = device.findingState().problem
            assertEquals(listOf(RemedyButton.Update), problem?.buttons)
            assertEquals(offer, problem?.update)
            assertTrue(problem?.enables(RemedyButton.Update) == true)
            device.remedy(RemedyButton.Update)
            advanceUntilIdle()

            assertEquals(Confirming.Update(offer.lines, offer.warning), device.findingState().confirming)
            device.confirmUpdate()
            advanceUntilIdle()
            sentAlone(DeviceIntent.Update)
        }

    @Test
    fun `device view model locks update on finding when offer is locked`() =
        runTest(dispatcher) {
            val locked = updateOffer(lock = TextLine("this build names no release", Tone.HINT))
            val connect = connectModel(problem = problem(Remedy.UPDATE_BRIDGE, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect, update = update(offer = locked))))

            assertFalse(device.findingState().problem?.enables(RemedyButton.Update) ?: true)
            device.remedy(RemedyButton.Update)
            advanceUntilIdle()

            assertNull(device.findingState().confirming)
        }

    @Test
    fun `device view model shows no update on finding when model gives no offer`() =
        runTest(dispatcher) {
            val connect = connectModel(problem = problem(Remedy.UPDATE_BRIDGE, bridge = "44:C0"))
            val device = viewModel(finding(deviceModel(connect = connect)))

            assertEquals(emptyList<RemedyButton>(), device.findingState().problem?.buttons)
        }

    @Test
    fun `device view model shows no update on connecting`() =
        runTest(dispatcher) {
            // The problem settles at no device, where UPDATE's confirmation opens.
            val connect = connectModel(problem = problem(Remedy.UPDATE_BRIDGE, bridge = "44:C0"))
            val device =
                viewModel(
                    appModel(stage = Stage.CONNECTING, device = deviceModel(connect = connect, update = update(offer = updateOffer()))),
                )

            assertEquals(emptyList<RemedyButton>(), device.connectingState().problem?.buttons)
        }

    @Test
    fun `remedy buttons give an entry when asked for any remedy`() {
        val expected =
            mapOf(
                Remedy.TURN_BLUETOOTH_ON to listOf(RemedyButton.TurnOn),
                Remedy.GRANT_BLUETOOTH to listOf(RemedyButton.Allow),
                Remedy.GRANT_LOCATION to listOf(RemedyButton.AllowLocation),
                Remedy.TURN_LOCATION_ON to listOf(RemedyButton.TurnOnLocation, RemedyButton.TryAgain),
                Remedy.RETRY to listOf(RemedyButton.TryAgain),
                Remedy.ACCEPT_PAIRING to emptyList(),
                Remedy.POWER_CYCLE_BRIDGE to listOf(RemedyButton.TryAgain, RemedyButton.BluetoothSettings),
                Remedy.FORGET_IN_SYSTEM_SETTINGS to listOf(RemedyButton.BluetoothSettings),
                Remedy.UPDATE_BRIDGE to listOf(RemedyButton.Update),
                Remedy.UPDATE_APP to emptyList(),
                Remedy.WAIT to emptyList(),
            )

        // Every remedy has a row here, so a new one fails this test until the tab draws it.
        Remedy.entries.forEach { remedy -> assertEquals(expected[remedy], remedyButtons(remedy), remedy.name) }
    }

    @Test
    fun `strings name no bridge or chip when read`() {
        // Gradle runs a module's unit tests from the module's directory. The list is the one
        // `crates/wartui-mobile/src/wording.rs`'s test refuses.
        val strings = File("src/main/res/values/strings.xml").readText()
        val jargon =
            listOf("bridge", "ch343", "carrier", "host behind", "off bus", "store dropped")
                .filter { strings.contains(it, ignoreCase = true) } +
                // A `:` or `_` joins a word, so an address's octet is never read as the chip.
                listOfNotNull("C5".takeIf { strings.split(Regex("[^\\p{L}\\p{N}:_]+")).contains("C5") })

        assertEquals(emptyList<String>(), jargon)
    }

    private companion object {
        /** Every window but the one open until a pairing, each of which keeps the 2-minute line. */
        @JvmStatic
        fun windowsNotUntilBonded(): List<PairingShown> = listOf(PairingShown.Closed, PairingShown.Open(102u))

        /** The port with one device to connect to, not attached. */
        @JvmStatic
        fun oneDeviceOnPort(): List<UsbState> =
            listOf(
                UsbState.Plugged(granted = false, refused = false, asking = false),
                UsbState.Plugged(granted = false, refused = true, asking = false),
                UsbState.Plugged(granted = true, refused = false, asking = false),
                UsbState.Failed(UsbFailure.CouldNotOpen, null),
            )

        /** The port with no device, or several, where CONNECT attaches none. */
        @JvmStatic
        fun noOneDeviceOnPort(): List<UsbState> = listOf(UsbState.Absent, UsbState.Several)
    }
}
