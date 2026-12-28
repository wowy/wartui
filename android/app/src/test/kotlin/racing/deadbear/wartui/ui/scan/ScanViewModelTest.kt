package racing.deadbear.wartui.ui.scan

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
import org.junit.jupiter.params.provider.EnumSource
import org.junit.jupiter.params.provider.ValueSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.doAnswer
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.allowed
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.captureCard
import racing.deadbear.wartui.appcore.capturesModel
import racing.deadbear.wartui.appcore.scanModel
import racing.deadbear.wartui.appcore.startLock
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.BluetoothTotals
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.CellTotals
import racing.deadbear.wartui.core.FixWaitModel
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.LocationRemedy
import racing.deadbear.wartui.core.ScanIntent
import racing.deadbear.wartui.core.SourceTotal
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.StartLock
import racing.deadbear.wartui.core.SummaryModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.Wants
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.core.WifiBandTotals
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.SkippedMessages
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.source.CaptureBluetooth
import racing.deadbear.wartui.ui.kit.ChannelBar
import racing.deadbear.wartui.core.ChannelBar as CoreChannelBar

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class ScanViewModelTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var gate: PermissionGate

    @Mock private lateinit var screens: SystemScreens

    /** Read wherever a test reaches the prompter's message, which not every test does. */
    @Mock(strictness = Mock.Strictness.LENIENT)
    private lateinit var skipped: SkippedMessages

    private val dispatcher = StandardTestDispatcher()

    private val idle = appModel(stage = Stage.IDLE, scan = scanModel().copy(startLock = startLock()))

    private val permissions = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.Granted))

    private val serviceRefused = MutableStateFlow(false)

    /** What [skipped] holds, as the phone's store holds it. */
    private val held = MutableStateFlow<Set<AppPermission>>(emptySet())

    /** Read only where a capture starts with Bluetooth. */
    @Mock(strictness = Mock.Strictness.LENIENT)
    private lateinit var prefs: PhonePrefs

    private val saved = MutableStateFlow<PhonePrefsState?>(PhonePrefsState())

    /** The app's, so it outlives a view model. */
    private val capture = CaptureBluetooth()

    /** The prompters the last [viewModel] took, so a test can answer their messages. */
    private lateinit var location: LocationPrompter

    private lateinit var bluetooth: BluetoothPrompter

    private lateinit var notifications: NotificationPrompter

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun viewModel(model: AppModel): ScanViewModel = viewModel(MutableStateFlow(model))

    private fun viewModel(models: MutableStateFlow<AppModel>): ScanViewModel {
        whenever(core.models).thenReturn(models)
        whenever(gate.state).thenReturn(permissions)
        whenever(skipped.skipped).thenReturn(held)
        location = LocationPrompter(gate, skipped)
        whenever(prefs.state).thenReturn(saved)
        bluetooth = BluetoothPrompter(gate, skipped)
        notifications = NotificationPrompter(gate, skipped)
        return ScanViewModel(
            core,
            gate,
            screens,
            location,
            bluetooth,
            notifications,
            prefs,
            capture,
            serviceRefused,
            utcOffsetS = { OFFSET_S },
        )
    }

    private fun bluetoothReads(grant: Grant) {
        permissions.value = PermissionState(grant, Grant.Granted, Grant.Granted)
    }

    /** A capture at [stage], started with Bluetooth unless [bluetooth] is false. */
    private fun capturing(
        stage: Stage,
        bluetooth: Boolean = true,
    ) = appModel(stage = stage, scan = scanModel().copy(scansBluetooth = bluetooth))

    private fun ScanViewModel.offersBluetooth(): Boolean =
        when (val state = uiState.value) {
            is ScanUiState.NoBridge -> state.allowBluetooth
            is ScanUiState.Idle -> state.allowBluetooth
            is ScanUiState.FixWait -> state.allowBluetooth
            is ScanUiState.Scanning -> state.allowBluetooth
            ScanUiState.Stopping, is ScanUiState.Summary -> false
        }

    private fun locationReads(grant: Grant) {
        permissions.value = PermissionState(Grant.Granted, grant, Grant.Granted)
    }

    /** NO THANKS on location is kept, as the phone's store keeps it. */
    private fun locationSkipHolds() {
        whenever(skipped.skip(AppPermission.Location)).doAnswer {
            held.value = held.value + AppPermission.Location
        }
    }

    @Test
    fun `scan view model sends start with bluetooth when wifi bt is tapped`() =
        runTest(dispatcher) {
            locationReads(Grant.Granted)

            viewModel(idle).startWifiBt()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = true, utcOffsetS = OFFSET_S)))
        }

    @Test
    fun `scan view model sends start without bluetooth when wifi is tapped`() =
        runTest(dispatcher) {
            locationReads(Grant.Granted)

            viewModel(idle).startWifi()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = false, utcOffsetS = OFFSET_S)))
        }

    @Test
    fun `scan view model asks for location when start is tapped`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)

            viewModel(idle).startWifi()
            advanceUntilIdle()
            location.proceed()
            advanceUntilIdle()

            verifyBlocking(gate) { request(AppPermission.Location) }
        }

    @Test
    fun `scan view model starts capture and asks no location when operator answers no thanks`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)

            viewModel(idle).startWifi()
            advanceUntilIdle()
            location.noThanks()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = false, utcOffsetS = OFFSET_S)))
            verify(skipped).skip(AppPermission.Location)
            verifyBlocking(gate, never()) { request(AppPermission.Location) }
        }

    @Test
    fun `scan view model starts without a fix and asks no location when operator answers no thanks`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)

            viewModel(idle).startWithoutFix()
            advanceUntilIdle()
            location.noThanks()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Scan(ScanIntent.StartWithoutFix))
            verify(skipped).skip(AppPermission.Location)
            verifyBlocking(gate, never()) { request(AppPermission.Location) }
        }

    @Test
    fun `scan view model sends start without waiting for location answer`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            // The operator leaves the system's dialog up.
            whenever { gate.request(AppPermission.Location) }.doSuspendableAnswer { awaitCancellation() }
            val model = viewModel(idle)

            model.startWifiBt()
            advanceUntilIdle()
            location.proceed()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = true, utcOffsetS = OFFSET_S)))
            verifyBlocking(gate) { request(AppPermission.Location) }
        }

    @Test
    fun `scan view model asks for notifications after location when start is tapped`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.NotAsked, Grant.NotAsked)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            whenever { gate.request(AppPermission.Notifications) }.thenReturn(Grant.Granted)

            viewModel(idle).startWifi()
            advanceUntilIdle()
            location.proceed()
            advanceUntilIdle()
            notifications.proceed()
            advanceUntilIdle()

            // One system dialog at a time: location's first, as it places the capture.
            inOrder(gate) {
                verifyBlocking(gate) { request(AppPermission.Location) }
                verifyBlocking(gate) { request(AppPermission.Notifications) }
            }
        }

    @Test
    fun `scan view model starts capture and asks no notifications when operator answers no thanks`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked)

            viewModel(idle).startWifi()
            advanceUntilIdle()
            notifications.noThanks()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = false, utcOffsetS = OFFSET_S)))
            verify(skipped).skip(AppPermission.Notifications)
            verifyBlocking(gate, never()) { request(AppPermission.Notifications) }
        }

    @Test
    fun `scan view model says why notifications are asked only once location is answered`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.NotAsked, Grant.NotAsked)
            val answer = CompletableDeferred<Grant>()
            whenever { gate.request(AppPermission.Location) }.doSuspendableAnswer { answer.await() }

            viewModel(idle).startWifi()
            advanceUntilIdle()
            location.proceed()
            advanceUntilIdle()
            assertFalse(notifications.explaining.value)

            answer.complete(Grant.Granted)
            advanceUntilIdle()

            assertTrue(notifications.explaining.value)
        }

    @Test
    fun `scan view model says why notifications are asked only once location message is answered`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.Granted, Grant.NotAsked, Grant.NotAsked)

            viewModel(idle).startWifi()
            advanceUntilIdle()
            // One message at a time: location's first, as it places the capture.
            assertTrue(location.explaining.value)
            assertFalse(notifications.explaining.value)

            location.noThanks()
            advanceUntilIdle()

            assertFalse(location.explaining.value)
            assertTrue(notifications.explaining.value)
        }

    @Test
    fun `scan view model asks location then bluetooth then notifications when wifi bt starts with phone bluetooth on`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked)
            saved.value = PhonePrefsState(phoneBluetooth = true)
            val explaining = { listOf(location, bluetooth, notifications).map { it.explaining.value } }

            viewModel(idle).startWifiBt()
            advanceUntilIdle()

            // The capture starts whatever the answers, and one message shows at a time.
            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = true, utcOffsetS = OFFSET_S)))
            assertEquals(listOf(true, false, false), explaining())
            location.noThanks()
            advanceUntilIdle()
            assertEquals(listOf(false, true, false), explaining())
            bluetooth.noThanks()
            advanceUntilIdle()
            assertEquals(listOf(false, false, true), explaining())
        }

    @Test
    fun `scan view model asks no bluetooth when phone bluetooth is off or capture is wifi alone`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.Granted, Grant.Granted)
            val scan = viewModel(idle)

            scan.startWifiBt()
            advanceUntilIdle()
            assertFalse(bluetooth.explaining.value)

            saved.value = PhonePrefsState(phoneBluetooth = true)
            scan.startWifi()
            advanceUntilIdle()
            assertFalse(bluetooth.explaining.value)
        }

    @ParameterizedTest
    @CsvSource(
        // The switch, the grant, whether its message was skipped, and what idle offers.
        "true, Denied, false, true",
        "true, DeniedForGood, false, true",
        "true, NotAsked, true, true",
        // START asks by itself.
        "true, NotAsked, false, false",
        "true, Granted, false, false",
        "true, Granted, true, false",
        "false, Denied, false, false",
        "false, NotAsked, true, false",
    )
    fun `scan view model offers bluetooth while idle when phone bluetooth is on and start would not ask`(
        on: Boolean,
        grant: Grant,
        skips: Boolean,
        offers: Boolean,
    ) = runTest(dispatcher) {
        saved.value = PhonePrefsState(phoneBluetooth = on)
        bluetoothReads(grant)
        if (skips) held.value = setOf(AppPermission.Bluetooth)

        val model = viewModel(idle)
        // The first frame, before any flow is collected, says the same.
        assertEquals(offers, model.offersBluetooth())
        advanceUntilIdle()

        assertEquals(offers, model.offersBluetooth())
    }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING"])
    fun `scan view model offers bluetooth in capture when it was started with phone bluetooth on`(stage: Stage) =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(phoneBluetooth = true)
            bluetoothReads(Grant.Denied)
            val models = MutableStateFlow(idle)
            val model = viewModel(models)
            model.startWifiBt()
            models.value = capturing(stage)
            // The switch holds from the next Start, so this capture still wants the grant.
            saved.value = PhonePrefsState(phoneBluetooth = false)
            advanceUntilIdle()

            assertTrue(model.offersBluetooth())
            // The activity went and came back while the capture ran.
            val next = viewModel(models)
            advanceUntilIdle()
            assertTrue(next.offersBluetooth())
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING"])
    fun `scan view model offers no bluetooth in capture when phone bluetooth was off at its start`(stage: Stage) =
        runTest(dispatcher) {
            bluetoothReads(Grant.Denied)
            val models = MutableStateFlow(idle)
            val model = viewModel(models)
            model.startWifiBt()
            models.value = capturing(stage)
            saved.value = PhonePrefsState(phoneBluetooth = true)
            advanceUntilIdle()

            assertFalse(model.offersBluetooth())
        }

    @Test
    fun `scan view model offers no bluetooth in capture when it was started on wifi alone`() =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(phoneBluetooth = true)
            bluetoothReads(Grant.Denied)
            val models = MutableStateFlow(idle)
            val model = viewModel(models)
            advanceUntilIdle()
            assertTrue(model.offersBluetooth())

            model.startWifi()
            models.value = capturing(Stage.SCANNING, bluetooth = false)
            advanceUntilIdle()

            assertFalse(model.offersBluetooth())
        }

    @Test
    fun `scan view model offers no bluetooth in wifi capture when wifi bt was tapped after its start`() =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(phoneBluetooth = true)
            bluetoothReads(Grant.Denied)
            val models = MutableStateFlow(idle)
            val model = viewModel(models)
            // The core takes the first Start and refuses the second.
            model.startWifi()
            model.startWifiBt()
            models.value = capturing(Stage.SCANNING, bluetooth = false)
            advanceUntilIdle()

            assertFalse(model.offersBluetooth())
        }

    @Test
    fun `scan view model offers bluetooth only once start has asked when it was never asked`() =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(phoneBluetooth = true)
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.Granted)
            val models = MutableStateFlow(idle)
            val model = viewModel(models)
            model.startWifiBt()
            models.value = capturing(Stage.SCANNING)
            advanceUntilIdle()
            assertTrue(location.explaining.value)
            assertFalse(model.offersBluetooth())

            location.dismissed()
            advanceUntilIdle()
            assertTrue(bluetooth.explaining.value)
            assertFalse(model.offersBluetooth())

            // Swiped away, it leaves the capture without Bluetooth and nothing else to ask.
            bluetooth.dismissed()
            advanceUntilIdle()
            assertTrue(model.offersBluetooth())
        }

    @Test
    fun `scan view model offers no bluetooth once it is granted`() =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(phoneBluetooth = true)
            bluetoothReads(Grant.Denied)
            val models = MutableStateFlow(idle)
            val model = viewModel(models)
            model.startWifiBt()
            models.value = capturing(Stage.SCANNING)
            advanceUntilIdle()
            assertTrue(model.offersBluetooth())

            bluetoothReads(Grant.Granted)
            advanceUntilIdle()

            assertFalse(model.offersBluetooth())
        }

    @ParameterizedTest
    @EnumSource(Grant::class, names = ["Denied", "NotAsked"])
    fun `scan view model asks android for bluetooth when allow bluetooth is tapped`(grant: Grant) =
        runTest(dispatcher) {
            bluetoothReads(grant)
            whenever { gate.request(AppPermission.Bluetooth) }.thenReturn(Grant.Granted)

            viewModel(idle).allowBluetooth()
            advanceUntilIdle()

            // The button names the permission, so no message comes first.
            assertFalse(bluetooth.explaining.value)
            verifyBlocking(gate) { request(AppPermission.Bluetooth) }
            verifyNoInteractions(screens)
        }

    @Test
    fun `scan view model opens app settings when allow bluetooth is tapped after a refusal for good`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.DeniedForGood)

            viewModel(idle).allowBluetooth()
            advanceUntilIdle()

            verify(screens).appSettings()
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `scan view model asks for location when remedy is grant`() =
        runTest(dispatcher) {
            locationReads(Grant.Denied)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val scan = scanModel().copy(startLock = startLock(), locationRemedy = LocationRemedy.GRANT)

            viewModel(appModel(stage = Stage.IDLE, scan = scan)).remedy()
            advanceUntilIdle()

            // The prompter asks only while never asked; the remedy asks again after a refusal.
            verifyBlocking(gate) { request(AppPermission.Location) }
            verifyNoInteractions(screens)
        }

    @Test
    fun `scan view model opens app settings when location is denied for good`() =
        runTest(dispatcher) {
            locationReads(Grant.DeniedForGood)
            val scan = scanModel().copy(startLock = startLock(), locationRemedy = LocationRemedy.GRANT)

            viewModel(appModel(stage = Stage.IDLE, scan = scan)).remedy()
            advanceUntilIdle()

            verify(screens).appSettings()
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `scan view model asks for precise location when remedy is precise`() =
        runTest(dispatcher) {
            // Approximate held: the location request is Android's own offer to change to precise.
            locationReads(Grant.Denied)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val scan = scanModel().copy(startLock = startLock(), locationRemedy = LocationRemedy.PRECISE)

            viewModel(appModel(stage = Stage.IDLE, scan = scan)).remedy()
            advanceUntilIdle()

            verifyBlocking(gate) { request(AppPermission.Location) }
            verifyNoInteractions(screens)
        }

    @Test
    fun `scan view model opens app settings when precise was refused for good`() =
        runTest(dispatcher) {
            locationReads(Grant.DeniedForGood)
            val scan = scanModel().copy(startLock = startLock(), locationRemedy = LocationRemedy.PRECISE)

            viewModel(appModel(stage = Stage.IDLE, scan = scan)).remedy()
            advanceUntilIdle()

            verify(screens).appSettings()
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `scan view model opens location settings when remedy is turn on`() =
        runTest(dispatcher) {
            val scan = scanModel().copy(startLock = startLock(), locationRemedy = LocationRemedy.TURN_ON)

            viewModel(appModel(stage = Stage.IDLE, scan = scan)).remedy()
            advanceUntilIdle()

            verify(screens).locationSettings()
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `scan view model offers grant while waiting for a fix when location was never asked`() =
        runTest(dispatcher) {
            // The operator dismissed the dialog Start showed: the feed reports nothing, so the
            // model offers no remedy.
            locationReads(Grant.NotAsked)
            val line = TextLine("no fix from the phone yet", Tone.WARNING)
            val scan = scanModel().copy(fixWait = FixWaitModel(line, waitedS = 12UL))
            val model = viewModel(appModel(stage = Stage.WAITING_FOR_FIX, scan = scan))
            advanceUntilIdle()

            assertEquals(
                ScanUiState
                    .FixWait(
                        line,
                        12UL,
                        noDevice = null,
                        LocationRemedy.GRANT,
                        allowBluetooth = false,
                        confirmingStop = false,
                        foregroundOnly = null,
                    ),
                model.uiState.value,
            )
        }

    @Test
    fun `scan view model asks for location when grant is tapped while waiting for a fix`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val scan = scanModel().copy(fixWait = FixWaitModel(TextLine("no fix from the phone yet", Tone.WARNING), 12UL))

            viewModel(appModel(stage = Stage.WAITING_FOR_FIX, scan = scan)).remedy()
            advanceUntilIdle()

            verifyBlocking(gate) { request(AppPermission.Location) }
            verifyNoInteractions(screens)
        }

    @Test
    fun `scan view model asks android directly when grant is tapped after location no thanks`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            locationSkipHolds()
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val models = MutableStateFlow(idle)
            val model = viewModel(models)
            model.startWifi()
            advanceUntilIdle()
            location.noThanks()
            advanceUntilIdle()

            // NO THANKS answers Android nothing: the wait still offers the grant.
            val line = TextLine("no fix from the phone yet", Tone.WARNING)
            models.value = appModel(stage = Stage.WAITING_FOR_FIX, scan = scanModel().copy(fixWait = FixWaitModel(line, waitedS = 12UL)))
            advanceUntilIdle()
            assertEquals(
                ScanUiState
                    .FixWait(
                        line,
                        12UL,
                        noDevice = null,
                        LocationRemedy.GRANT,
                        allowBluetooth = false,
                        confirmingStop = false,
                        foregroundOnly = null,
                    ),
                model.uiState.value,
            )

            // The button names the permission, so it asks Android with no message.
            model.remedy()
            advanceUntilIdle()

            assertFalse(location.explaining.value)
            verifyBlocking(gate) { request(AppPermission.Location) }
        }

    @Test
    fun `scan view model offers no remedy when idle and location was never asked`() =
        runTest(dispatcher) {
            // A remembered device reaches idle at launch, with nobody having acted.
            locationReads(Grant.NotAsked)
            val model = viewModel(idle)
            advanceUntilIdle()

            assertEquals(
                ScanUiState.Idle(idle.scan.headline, idle.scan.position, startLock = startLock(), remedy = null, allowBluetooth = false),
                model.uiState.value,
            )
        }

    /** No device and none connecting, with a scan from the phone's own radios open to START. */
    private val alone =
        appModel(stage = Stage.NO_BRIDGE, scan = scanModel().copy(noDevice = READY, startLock = startLock()))

    private fun ScanViewModel.noBridge() = assertInstanceOf(ScanUiState.NoBridge::class.java, uiState.value)

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["NO_BRIDGE", "CONNECTING"])
    fun `scan view model shows each start's own lock when no device is up`(stage: Stage) =
        runTest(dispatcher) {
            val why = TextLine("turn on phone Bluetooth in Settings, or connect a device", Tone.WARNING)
            val lock = StartLock(wifi = null, wifiBluetooth = why)
            val model = viewModel(appModel(stage = stage, scan = scanModel().copy(noDevice = READY, startLock = lock)))

            assertEquals(ScanUiState.NoBridge(READY, lock, remedy = null, allowBluetooth = false), model.uiState.value)
        }

    @ParameterizedTest
    @CsvSource(
        // The grant, whether approximate is held, and the remedy with no device.
        "Granted, false, ",
        // START asks by itself.
        "NotAsked, false, ",
        "Denied, false, GRANT",
        "DeniedForGood, false, GRANT",
        "Denied, true, PRECISE",
        "DeniedForGood, true, PRECISE",
    )
    fun `scan view model takes location remedy from the grant when no device is up`(
        grant: Grant,
        approximate: Boolean,
        remedy: LocationRemedy?,
    ) = runTest(dispatcher) {
        permissions.value = PermissionState(Grant.Granted, grant, Grant.Granted, approximate)
        // The core words no position with no device, so whatever it says of the location is not read.
        val model = viewModel(alone.copy(scan = alone.scan.copy(locationRemedy = LocationRemedy.TURN_ON)))
        advanceUntilIdle()

        assertEquals(remedy, model.noBridge().remedy)
    }

    @Test
    fun `scan view model offers no location remedy when no device is up and every start is locked`() =
        runTest(dispatcher) {
            locationReads(Grant.Denied)

            assertNull(viewModel(appModel(stage = Stage.CONNECTING)).noBridge().remedy)
        }

    @Test
    fun `scan view model asks for location when remedy is tapped with no device up`() =
        runTest(dispatcher) {
            locationReads(Grant.Denied)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)

            viewModel(alone).remedy()
            advanceUntilIdle()

            verifyBlocking(gate) { request(AppPermission.Location) }
            verifyNoInteractions(screens)
        }

    @Test
    fun `scan view model asks for nothing when model wants location with no device up`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked)
            val wanting = alone.copy(wants = Wants(location = true, keepAlive = false))
            val models = MutableStateFlow(wanting)
            viewModel(models)
            advanceUntilIdle()

            // The operator turns a switch off, then on: the core wants location again.
            saved.value = PhonePrefsState(phoneWifi = false, phoneCell = false)
            models.value = appModel()
            advanceUntilIdle()
            saved.value = PhonePrefsState(phoneWifi = true, phoneBluetooth = true)
            models.value = wanting
            advanceUntilIdle()

            assertEquals(listOf(false, false, false), listOf(location, bluetooth, notifications).map { it.explaining.value })
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `scan view model starts and asks location then bluetooth when wifi bt is tapped with no device up`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.Granted)
            saved.value = PhonePrefsState(phoneBluetooth = true)

            viewModel(alone).startWifiBt()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = true, utcOffsetS = OFFSET_S)))
            assertEquals(listOf(true, false), listOf(location, bluetooth).map { it.explaining.value })
            location.noThanks()
            advanceUntilIdle()
            assertEquals(listOf(false, true), listOf(location, bluetooth).map { it.explaining.value })
        }

    @Test
    fun `scan view model asks location alone when wifi is tapped with no device up`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.Granted)
            saved.value = PhonePrefsState(phoneBluetooth = true)

            viewModel(alone).startWifi()
            advanceUntilIdle()
            assertTrue(location.explaining.value)
            location.noThanks()
            advanceUntilIdle()

            assertFalse(bluetooth.explaining.value)
        }

    @ParameterizedTest
    @CsvSource("true, Denied, true", "true, NotAsked, false", "true, Granted, false", "false, Denied, false")
    fun `scan view model offers bluetooth with no device up when switch is on and start would not ask`(
        on: Boolean,
        grant: Grant,
        offers: Boolean,
    ) = runTest(dispatcher) {
        saved.value = PhonePrefsState(phoneBluetooth = on)
        bluetoothReads(grant)

        assertEquals(offers, viewModel(alone).offersBluetooth())
    }

    @Test
    fun `scan view model says no device and shows no nodes when capture has none`() =
        runTest(dispatcher) {
            val scan = scanModel().copy(noDevice = RUNNING, nodesLine = null)
            val models = MutableStateFlow(appModel(stage = Stage.WAITING_FOR_FIX, scan = scan))
            val model = viewModel(models)
            assertEquals(RUNNING, assertInstanceOf(ScanUiState.FixWait::class.java, model.uiState.value).noDevice)

            models.value = appModel(stage = Stage.SCANNING, scan = scan)
            advanceUntilIdle()

            val state = assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value)
            assertEquals(RUNNING, state.noDevice)
            assertNull(state.nodesLine)
        }

    @Test
    fun `scan view model shows nodes and no line of its own when capture has a device`() =
        runTest(dispatcher) {
            val nodes = TextLine("13 of 14 ok", Tone.TEXT)
            val usb = LinkModel(LinkOver.USB, up = true, line = TextLine("USB 44:C0 up", Tone.OK))
            val model = viewModel(appModel(stage = Stage.SCANNING, link = usb, scan = scanModel().copy(nodesLine = nodes)))

            val state = assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value)
            assertEquals(nodes, state.nodesLine)
            assertNull(state.noDevice)
        }

    @Test
    fun `scan view model says no foreground only when location alone is granted and capture has no device`() =
        runTest(dispatcher) {
            bluetoothReads(Grant.Denied)
            val model = viewModel(appModel(stage = Stage.SCANNING))

            assertNull(assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value).foregroundOnly)
        }

    @Test
    fun `scan view model locks start when model says why`() =
        runTest(dispatcher) {
            val why = TextLine("no node is ready", Tone.WARNING)
            val scan = scanModel().copy(startLock = startLock(why))
            val model = viewModel(appModel(stage = Stage.IDLE, scan = scan))
            advanceUntilIdle()

            assertEquals(
                ScanUiState.Idle(scan.headline, scan.position, startLock = startLock(why), remedy = null, allowBluetooth = false),
                model.uiState.value,
            )
        }

    @Test
    fun `scan view model locks start when update runs`() =
        runTest(dispatcher) {
            val why = TextLine("an update is running", Tone.WARNING)
            val scan = scanModel().copy(startLock = startLock(why))
            val model = viewModel(appModel(stage = Stage.UPDATING, scan = scan))
            advanceUntilIdle()

            assertEquals(
                ScanUiState.Idle(scan.headline, scan.position, startLock = startLock(why), remedy = null, allowBluetooth = false),
                model.uiState.value,
            )
        }

    @Test
    fun `scan view model shows fix wait when model awaits fix`() =
        runTest(dispatcher) {
            val line = TextLine("no fix from the phone yet", Tone.WARNING)
            val scan = scanModel().copy(fixWait = FixWaitModel(line, waitedS = 12UL))
            val model = viewModel(appModel(stage = Stage.WAITING_FOR_FIX, scan = scan))
            advanceUntilIdle()

            assertEquals(
                ScanUiState
                    .FixWait(
                        line,
                        12UL,
                        noDevice = null,
                        remedy = null,
                        allowBluetooth = false,
                        confirmingStop = false,
                        foregroundOnly = null,
                    ),
                model.uiState.value,
            )
        }

    @Test
    fun `scan view model sends stop only when confirmed`() =
        runTest(dispatcher) {
            val model = viewModel(appModel(stage = Stage.SCANNING))

            model.stop()
            advanceUntilIdle()
            verify(core, never()).send(any())
            assertEquals(true, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)

            model.confirmStop()
            advanceUntilIdle()
            verify(core).send(WartuiIntent.Scan(ScanIntent.Stop))
            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model shows no stop confirmation when no capture runs`() =
        runTest(dispatcher) {
            // The notification's Stop arrives after the capture has ended on its own.
            val models = MutableStateFlow(idle)
            val model = viewModel(models)

            model.stop()
            models.value = appModel(stage = Stage.SCANNING)
            advanceUntilIdle()

            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model says foreground only when no service type is permitted`() =
        runTest(dispatcher) {
            // A simulated scan asks no Bluetooth, and here location was refused.
            permissions.value = PermissionState(Grant.NotAsked, Grant.Denied, Grant.Granted)
            val scan = scanModel().copy(fixWait = FixWaitModel(TextLine("no fix from the phone yet", Tone.WARNING), 12UL))
            val model = viewModel(appModel(stage = Stage.WAITING_FOR_FIX, scan = scan))
            advanceUntilIdle()

            assertEquals(ForegroundOnly.Ungranted, (model.uiState.value as? ScanUiState.FixWait)?.foregroundOnly)
        }

    @Test
    fun `scan view model says no foreground only when link is usb and nothing is granted`() =
        runTest(dispatcher) {
            permissions.value = PermissionState(Grant.NotAsked, Grant.Denied, Grant.Granted)
            val usb = LinkModel(LinkOver.USB, up = true, line = TextLine("USB 44:C0 up", Tone.OK))
            val model = viewModel(appModel(stage = Stage.SCANNING, link = usb))
            advanceUntilIdle()

            assertNull(assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value).foregroundOnly)
        }

    @Test
    fun `scan view model scales bars and marks band starts and guides when model charts channels`() =
        runTest(dispatcher) {
            val chart =
                listOf(
                    CoreChannelBar(channel = 1u, sightings = 50uL, startsBand = true, guide = false),
                    CoreChannelBar(channel = 2u, sightings = 0uL, startsBand = false, guide = false),
                    CoreChannelBar(channel = 6u, sightings = 200uL, startsBand = false, guide = true),
                )
            val model = viewModel(appModel(stage = Stage.SCANNING, scan = scanModel().copy(chart = chart)))
            advanceUntilIdle()

            val state = assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value)
            val expected =
                listOf(
                    ChannelBar("1", 0.25f, startsBand = true, guide = false),
                    ChannelBar("2", 0f, startsBand = false, guide = false),
                    ChannelBar("6", 1f, startsBand = false, guide = true),
                )
            assertEquals(expected, state.bars)
        }

    @Test
    fun `scan view model shows source lines when model carries them`() =
        runTest(dispatcher) {
            val sources = listOf(TextLine("phone Wi-Fi 1,204", Tone.OK), TextLine("phone Bluetooth not allowed", Tone.WARNING))
            val model = viewModel(appModel(stage = Stage.SCANNING, scan = scanModel().copy(sources = sources)))
            advanceUntilIdle()

            assertEquals(sources, assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value).sources)
        }

    @Test
    fun `scan view model shows no source lines when model carries none`() =
        runTest(dispatcher) {
            val model = viewModel(appModel(stage = Stage.SCANNING))
            advanceUntilIdle()

            assertEquals(emptyList<TextLine>(), assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value).sources)
        }

    @Test
    fun `scan view model says foreground only when the service is refused`() =
        runTest(dispatcher) {
            // Every grant is held, and Android refused the service all the same.
            serviceRefused.value = true
            val model = viewModel(appModel(stage = Stage.SCANNING))
            advanceUntilIdle()

            assertEquals(ForegroundOnly.Refused, (model.uiState.value as? ScanUiState.Scanning)?.foregroundOnly)
        }

    @Test
    fun `scan view model says not granted before refused when both hold`() =
        runTest(dispatcher) {
            // Granting location is the remedy the operator has, so it is the one the tab names.
            permissions.value = PermissionState(Grant.NotAsked, Grant.Denied, Grant.Granted)
            serviceRefused.value = true
            val model = viewModel(appModel(stage = Stage.SCANNING))
            advanceUntilIdle()

            assertEquals(ForegroundOnly.Ungranted, (model.uiState.value as? ScanUiState.Scanning)?.foregroundOnly)
        }

    @Test
    fun `scan view model starts next scan without stop confirmation when capture stopped itself`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(stage = Stage.SCANNING))
            val model = viewModel(models)
            model.stop()
            advanceUntilIdle()

            // The capture stops itself with the confirmation up, then the operator starts again.
            models.value = appModel(stage = Stage.SUMMARY)
            advanceUntilIdle()
            models.value = appModel(stage = Stage.SCANNING)
            advanceUntilIdle()

            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model opens no stop confirmation when stop lands as the capture stops itself`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(stage = Stage.SCANNING))
            val model = viewModel(models)
            // The notification's Stop lands after the stage clears the flag and before the tab's
            // state catches up: this collector subscribes after the view model's own and before
            // the tab state's, so it runs between them.
            backgroundScope.launch {
                models.collect { if (it.stage == Stage.SUMMARY) model.stop() }
            }
            advanceUntilIdle()

            models.value = appModel(stage = Stage.SUMMARY)
            advanceUntilIdle()
            models.value = appModel(stage = Stage.SCANNING)
            advanceUntilIdle()

            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model opens no stop confirmation when capture is stopping`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(stage = Stage.STOPPING))
            val model = viewModel(models)

            model.stop()
            models.value = appModel(stage = Stage.SCANNING)
            advanceUntilIdle()

            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model clears stop confirmation when wifi is started`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(stage = Stage.SCANNING))
            val model = viewModel(models)
            model.stop()
            advanceUntilIdle()

            // The capture ends and the next starts before the stage's collector runs.
            models.value = idle
            model.startWifi()
            models.value = appModel(stage = Stage.SCANNING)
            advanceUntilIdle()

            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model clears stop confirmation when wifi bt is started`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(stage = Stage.SCANNING))
            val model = viewModel(models)
            model.stop()
            advanceUntilIdle()

            models.value = idle
            model.startWifiBt()
            models.value = appModel(stage = Stage.SCANNING)
            advanceUntilIdle()

            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model clears stop confirmation when started without a fix`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(stage = Stage.WAITING_FOR_FIX))
            val model = viewModel(models)
            model.stop()
            advanceUntilIdle()

            model.startWithoutFix()
            models.value = appModel(stage = Stage.SCANNING)
            advanceUntilIdle()

            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model shows bluetooth count at zero when capture scans bluetooth`() =
        runTest(dispatcher) {
            val scan = scanModel().copy(scansBluetooth = true, uniqueBluetooth = 0UL)
            val model = viewModel(appModel(stage = Stage.SCANNING, scan = scan))
            advanceUntilIdle()

            assertEquals(0UL, assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value).uniqueBluetooth)
        }

    @Test
    fun `scan view model shows no bluetooth count when capture scans wifi only`() =
        runTest(dispatcher) {
            val scan = scanModel().copy(scansBluetooth = false, uniqueBluetooth = 0UL)
            val model = viewModel(appModel(stage = Stage.SCANNING, scan = scan))
            advanceUntilIdle()

            assertNull(assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value).uniqueBluetooth)
        }

    @Test
    fun `scan view model shows stats without reason when operator stopped`() =
        runTest(dispatcher) {
            val summary = summaryModel(sources = listOf(SourceTotal("phone Wi-Fi", TextLine("1,204 sightings", Tone.TEXT))))
            val model = viewModel(stopped(summary))
            advanceUntilIdle()

            val shown = model.report()
            assertEquals(summary, shown.capture)
            assertNull(shown.capture.reason)
        }

    @Test
    fun `scan view model shows stats and reason when capture stopped itself`() =
        runTest(dispatcher) {
            val summary = summaryModel(reason = TextLine("stopped: storage full", Tone.WARNING))
            val model = viewModel(stopped(summary))
            advanceUntilIdle()

            assertEquals(summary, model.report().capture)
        }

    @Test
    fun `scan view model shows no bluetooth or sources in summary when nodes scanned wifi only`() =
        runTest(dispatcher) {
            val model = viewModel(stopped(summaryModel(bluetooth = null, sources = emptyList())))
            advanceUntilIdle()

            val shown = model.report().capture
            assertNull(shown.bluetooth)
            assertEquals(emptyList<SourceTotal>(), shown.sources)
        }

    @Test
    fun `scan view model shows bluetooth at zero in summary when capture scanned it and heard none`() =
        runTest(dispatcher) {
            val none = BluetoothTotals(unique = 0UL, sightings = 0UL)
            val model = viewModel(stopped(summaryModel(bluetooth = none)))
            advanceUntilIdle()

            assertEquals(none, model.report().capture.bluetooth)
        }

    @ParameterizedTest
    @ValueSource(longs = [0L, 12L])
    fun `scan view model shows unique cells apart from other counts when phone hears cells`(unique: Long) =
        runTest(dispatcher) {
            val cells = CellTotals(unique = unique.toULong(), sightings = 31UL)
            val scan = scanModel().copy(scansBluetooth = false, uniqueWifi = 1204UL, cells = cells)
            val model = viewModel(appModel(stage = Stage.SCANNING, scan = scan))
            advanceUntilIdle()

            val shown = assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value)
            assertEquals(unique.toULong(), shown.uniqueCells)
            assertEquals(1204UL, shown.uniqueWifi)
            assertNull(shown.uniqueBluetooth)
        }

    @Test
    fun `scan view model shows no cells when capture has no cell source`() =
        runTest(dispatcher) {
            val model = viewModel(appModel(stage = Stage.SCANNING, scan = scanModel().copy(cells = null)))
            advanceUntilIdle()

            assertNull(assertInstanceOf(ScanUiState.Scanning::class.java, model.uiState.value).uniqueCells)
        }

    @Test
    fun `scan view model keeps cell totals in summary when phone heard cells`() =
        runTest(dispatcher) {
            val cells = CellTotals(unique = 12UL, sightings = 31UL)
            val model = viewModel(stopped(summaryModel(cells = cells)))
            advanceUntilIdle()

            assertEquals(cells, model.report().capture.cells)
        }

    @Test
    fun `scan view model shows no report or upload when model carries no summary`() =
        runTest(dispatcher) {
            val model = viewModel(stopped(summary = null))
            advanceUntilIdle()

            assertEquals(ScanUiState.Summary(report = null), model.uiState.value)
        }

    @Test
    fun `scan view model opens upload once the stopped capture is listed`() =
        runTest(dispatcher) {
            // Another capture's lock is not this one's.
            val other = captureCard("other.db", can = allowed(upload = TextLine("unreadable", Tone.HINT)))
            val models = MutableStateFlow(stopped(summaryModel(), other))
            val model = viewModel(models)
            advanceUntilIdle()
            assertEquals(SummaryUpload.Unlisted, model.report().upload)

            models.value = stopped(summaryModel(), captureCard(CAPTURE), other)
            advanceUntilIdle()

            assertEquals(SummaryUpload.Open, model.report().upload)
        }

    @Test
    fun `scan view model locks upload with reason when capture card locks it`() =
        runTest(dispatcher) {
            val testData = TextLine("test data", Tone.HINT)
            val model = viewModel(stopped(summaryModel(), captureCard(CAPTURE, can = allowed(upload = testData))))
            advanceUntilIdle()

            assertEquals(SummaryUpload.Locked(testData), model.report().upload)
        }

    private fun stopped(
        summary: SummaryModel?,
        vararg cards: CaptureCard,
    ) = appModel(
        stage = Stage.SUMMARY,
        scan = scanModel().copy(summary = summary),
        captures = capturesModel(rows = cards.toList()),
    )

    private fun summaryModel(
        reason: TextLine? = null,
        bluetooth: BluetoothTotals? = BluetoothTotals(unique = 312UL, sightings = 4521UL),
        sources: List<SourceTotal> = emptyList(),
        cells: CellTotals? = null,
    ) = SummaryModel(
        file = CAPTURE,
        written = 120UL,
        dropped = 3UL,
        reason = reason,
        elapsedS = 3723UL,
        uniqueWifi = 1204UL,
        uniqueWifiByBand = WifiBandTotals(ghz24 = 707UL, ghz5 = 582UL, ghz6 = 0UL),
        wifiSightings = 8123UL,
        bluetooth = bluetooth,
        sources = sources,
        cells = cells,
    )

    private fun ScanViewModel.report(): SummaryReport =
        requireNotNull(assertInstanceOf(ScanUiState.Summary::class.java, uiState.value).report)

    private companion object {
        const val OFFSET_S = 3600
        const val CAPTURE = "capture.db"

        /** The core's line where a capture with no device could start, and its line while one runs. */
        val READY = TextLine("no device connected: this phone's radios only", Tone.HINT)
        val RUNNING = TextLine("no device: this phone's radios only", Tone.HINT)
    }
}
