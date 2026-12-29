package racing.deadbear.wartui.ui.shell

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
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
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
import org.junit.jupiter.params.provider.EnumSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.never
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.settingsModel
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Notice
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.Wants
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.BluetoothPrompter
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.NotificationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.SkippedMessages
import racing.deadbear.wartui.ui.kit.Tab

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class ShellViewModelTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var gate: PermissionGate

    @Mock private lateinit var skipped: SkippedMessages

    private val dispatcher = StandardTestDispatcher()

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun `shell shows notice when model carries one`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel())
            whenever(core.models).thenReturn(models)
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
            val notice = Notice(1UL, TextLine("capture saved", Tone.OK))

            models.value = appModel(notice = notice)
            advanceUntilIdle()

            assertEquals(notice, shell.uiState.value.notice)
        }

    @Test
    fun `shell hides notice when dismissed`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(notice = Notice(1UL, TextLine("capture saved", Tone.OK))))
            whenever(core.models).thenReturn(models)
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
            advanceUntilIdle()

            shell.dismissNotice()
            advanceUntilIdle()

            assertNull(shell.uiState.value.notice)
        }

    @Test
    fun `shell shows next notice when another follows a dismissed one`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel(notice = Notice(1UL, TextLine("capture saved", Tone.OK))))
            whenever(core.models).thenReturn(models)
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
            advanceUntilIdle()
            shell.dismissNotice()
            advanceUntilIdle()
            val next = Notice(2UL, TextLine("fan 70% sent to the device", Tone.OK))

            models.value = appModel(notice = next)
            advanceUntilIdle()

            assertEquals(next, shell.uiState.value.notice)
        }

    @Test
    fun `shell shows notice again when same words come with a new id`() =
        runTest(dispatcher) {
            val line = TextLine("WDGWars key not saved", Tone.WARNING)
            val models = MutableStateFlow(appModel(notice = Notice(1UL, line)))
            whenever(core.models).thenReturn(models)
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
            advanceUntilIdle()
            shell.dismissNotice()
            advanceUntilIdle()
            val again = Notice(2UL, line)

            // No clear between: the core says the same words again, numbered anew.
            models.value = appModel(notice = again)
            advanceUntilIdle()

            assertEquals(again, shell.uiState.value.notice)
        }

    @Test
    fun `shell shows notice again when it returns after clearing`() =
        runTest(dispatcher) {
            val line = TextLine("capture saved", Tone.OK)
            val models = MutableStateFlow(appModel(notice = Notice(1UL, line)))
            whenever(core.models).thenReturn(models)
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
            advanceUntilIdle()
            shell.dismissNotice()
            advanceUntilIdle()
            models.value = appModel()
            advanceUntilIdle()
            val again = Notice(2UL, line)

            models.value = appModel(notice = again)
            advanceUntilIdle()

            assertEquals(again, shell.uiState.value.notice)
        }

    @Test
    fun `shell marks device settings when model is dirty`() =
        runTest(dispatcher) {
            val models = MutableStateFlow(appModel())
            whenever(core.models).thenReturn(models)
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
            assertFalse(shell.uiState.value.deviceSettingsDirty)

            models.value = appModel(settings = settingsModel(dirty = true))
            advanceUntilIdle()

            assertTrue(shell.uiState.value.deviceSettingsDirty)
        }

    private fun startTab(
        stage: Stage,
        link: LinkModel? = null,
    ): Tab {
        val model = appModel(stage = stage)
        whenever(core.models).thenReturn(MutableStateFlow(if (link == null) model else model.copy(link = link)))
        return ShellViewModel(
            core,
            LocationPrompter(gate, skipped),
            NotificationPrompter(gate, skipped),
            BluetoothPrompter(gate, skipped),
        ).startTab
    }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING", "STOPPING", "SUMMARY"])
    fun `shell view model opens on scan when a capture has no device`(stage: Stage) =
        runTest(dispatcher) {
            assertEquals(Tab.Scan, startTab(stage))
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["NO_BRIDGE", "CONNECTING"])
    fun `shell view model opens on device when no device is up and no capture runs`(stage: Stage) =
        runTest(dispatcher) {
            assertEquals(Tab.Device, startTab(stage))
        }

    @ParameterizedTest
    @CsvSource("true, Scan", "false, Device")
    fun `shell view model opens by the link when a capture has a device`(
        up: Boolean,
        tab: Tab,
    ) = runTest(dispatcher) {
        assertEquals(tab, startTab(Stage.SCANNING, LinkModel(LinkOver.USB, up, TextLine("USB 44:C0", Tone.OK))))
    }

    /** A shell over a phone that never asked for location, with no message skipped. */
    private fun shellNeverAskedLocation(): ShellViewModel {
        whenever(core.models).thenReturn(MutableStateFlow(appModel()))
        whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
        whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, Grant.NotAsked, Grant.Granted)))
        return ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
    }

    @Test
    fun `shell view model asks for location when map tab opens`() =
        runTest(dispatcher) {
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val shell = shellNeverAskedLocation()

            shell.opened(Tab.Map)
            advanceUntilIdle()
            shell.continueLocation()
            advanceUntilIdle()

            verifyBlocking(gate) { request(AppPermission.Location) }
        }

    @Test
    fun `shell view model shows why location is asked when map tab opens`() =
        runTest(dispatcher) {
            val shell = shellNeverAskedLocation()
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingLocation)

            shell.opened(Tab.Map)
            advanceUntilIdle()

            assertTrue(shell.uiState.value.explainingLocation)
            assertFalse(shell.uiState.value.explainingNotifications)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `shell view model asks for location and closes message when operator continues`() =
        runTest(dispatcher) {
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val shell = shellNeverAskedLocation()
            shell.opened(Tab.Map)
            advanceUntilIdle()

            shell.continueLocation()
            advanceUntilIdle()

            assertFalse(shell.uiState.value.explainingLocation)
            verifyBlocking(gate) { request(AppPermission.Location) }
        }

    @Test
    fun `shell view model skips location message when operator answers no thanks`() =
        runTest(dispatcher) {
            val shell = shellNeverAskedLocation()
            shell.opened(Tab.Map)
            advanceUntilIdle()

            shell.noThanksLocation()
            advanceUntilIdle()

            assertFalse(shell.uiState.value.explainingLocation)
            verify(skipped).skip(AppPermission.Location)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `shell view model answers nothing when location message is dismissed`() =
        runTest(dispatcher) {
            val shell = shellNeverAskedLocation()
            shell.opened(Tab.Map)
            advanceUntilIdle()

            shell.dismissLocation()
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingLocation)

            // The next time the map opens says why again.
            shell.opened(Tab.Map)
            advanceUntilIdle()

            assertTrue(shell.uiState.value.explainingLocation)
            verify(skipped, never()).skip(any())
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `shell view model asks nothing when model reaches idle at launch`() =
        runTest(dispatcher) {
            // A remembered device connects at launch with nobody having tapped anything, and its
            // watch wants location from Idle on.
            val models = MutableStateFlow(appModel())
            whenever(core.models).thenReturn(models)
            ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))
            advanceUntilIdle()

            models.value =
                appModel(
                    stage = Stage.IDLE,
                    link = LinkModel(kind = LinkOver.BLUETOOTH, up = true, line = TextLine("device connected", Tone.OK)),
                ).copy(wants = Wants(location = true, keepAlive = false))
            advanceUntilIdle()

            verifyNoInteractions(gate)
        }

    @Test
    fun `shell view model asks no notifications when map tab opens`() =
        runTest(dispatcher) {
            whenever(core.models).thenReturn(MutableStateFlow(appModel()))
            whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
            whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked)))
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))

            shell.opened(Tab.Map)
            advanceUntilIdle()

            // The notification's grant is asked at Start alone.
            verifyBlocking(gate, never()) { request(AppPermission.Notifications) }
        }

    @Test
    fun `shell view model shows why notifications are asked while prompter explains`() =
        runTest(dispatcher) {
            whenever(core.models).thenReturn(MutableStateFlow(appModel()))
            whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
            whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked)))
            val notifications = NotificationPrompter(gate, skipped)
            val shell = ShellViewModel(core, LocationPrompter(gate, skipped), notifications, BluetoothPrompter(gate, skipped))
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingNotifications)

            val asking = launch { notifications.onAction() }
            advanceUntilIdle()
            assertTrue(shell.uiState.value.explainingNotifications)

            asking.cancel()
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingNotifications)
        }

    @Test
    fun `shell view model asks for notifications when operator continues`() =
        runTest(dispatcher) {
            whenever(core.models).thenReturn(MutableStateFlow(appModel()))
            whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
            whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked)))
            whenever { gate.request(AppPermission.Notifications) }.thenReturn(Grant.Granted)
            val notifications = NotificationPrompter(gate, skipped)
            val shell = ShellViewModel(core, LocationPrompter(gate, skipped), notifications, BluetoothPrompter(gate, skipped))
            launch { notifications.onAction() }
            advanceUntilIdle()

            shell.continueNotifications()
            advanceUntilIdle()

            assertFalse(shell.uiState.value.explainingNotifications)
            verifyBlocking(gate) { request(AppPermission.Notifications) }
        }

    @Test
    fun `shell view model skips notifications message when operator answers no thanks`() =
        runTest(dispatcher) {
            whenever(core.models).thenReturn(MutableStateFlow(appModel()))
            whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
            whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked)))
            val notifications = NotificationPrompter(gate, skipped)
            val shell = ShellViewModel(core, LocationPrompter(gate, skipped), notifications, BluetoothPrompter(gate, skipped))
            launch { notifications.onAction() }
            advanceUntilIdle()

            shell.noThanksNotifications()
            advanceUntilIdle()

            assertFalse(shell.uiState.value.explainingNotifications)
            verify(skipped).skip(AppPermission.Notifications)
            verifyBlocking(gate, never()) { request(AppPermission.Notifications) }
        }

    @Test
    fun `shell view model answers nothing when notifications message is dismissed`() =
        runTest(dispatcher) {
            whenever(core.models).thenReturn(MutableStateFlow(appModel()))
            whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
            whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked)))
            val notifications = NotificationPrompter(gate, skipped)
            val shell = ShellViewModel(core, LocationPrompter(gate, skipped), notifications, BluetoothPrompter(gate, skipped))
            launch { notifications.onAction() }
            advanceUntilIdle()

            shell.dismissNotifications()
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingNotifications)

            // The next Start or UPDATE says why again.
            val again = launch { notifications.onAction() }
            advanceUntilIdle()

            assertTrue(shell.uiState.value.explainingNotifications)
            verify(skipped, never()).skip(any())
            verifyBlocking(gate, never()) { request(AppPermission.Notifications) }
            again.cancel()
        }

    /** A shell over a phone that never asked for Bluetooth, with [bluetooth] as its prompter. */
    private fun bluetoothShell(bluetooth: BluetoothPrompter): ShellViewModel {
        whenever(core.models).thenReturn(MutableStateFlow(appModel()))
        whenever(skipped.skipped).thenReturn(MutableStateFlow(emptySet()))
        whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.NotAsked, Grant.Granted, Grant.Granted)))
        return ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), bluetooth)
    }

    @Test
    fun `shell view model shows why bluetooth is asked while prompter explains`() =
        runTest(dispatcher) {
            val bluetooth = BluetoothPrompter(gate, skipped)
            val shell = bluetoothShell(bluetooth)
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingBluetooth)

            val asking = launch { bluetooth.onAction() }
            advanceUntilIdle()
            assertTrue(shell.uiState.value.explainingBluetooth)

            asking.cancel()
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingBluetooth)
        }

    @Test
    fun `shell view model asks for bluetooth when operator continues`() =
        runTest(dispatcher) {
            val bluetooth = BluetoothPrompter(gate, skipped)
            val shell = bluetoothShell(bluetooth)
            whenever { gate.request(AppPermission.Bluetooth) }.thenReturn(Grant.Granted)
            launch { bluetooth.onAction() }
            advanceUntilIdle()

            shell.continueBluetooth()
            advanceUntilIdle()

            assertFalse(shell.uiState.value.explainingBluetooth)
            verifyBlocking(gate) { request(AppPermission.Bluetooth) }
        }

    @Test
    fun `shell view model skips bluetooth message when operator answers no thanks`() =
        runTest(dispatcher) {
            val bluetooth = BluetoothPrompter(gate, skipped)
            val shell = bluetoothShell(bluetooth)
            launch { bluetooth.onAction() }
            advanceUntilIdle()

            shell.noThanksBluetooth()
            advanceUntilIdle()

            assertFalse(shell.uiState.value.explainingBluetooth)
            verify(skipped).skip(AppPermission.Bluetooth)
            verifyBlocking(gate, never()) { request(AppPermission.Bluetooth) }
        }

    @Test
    fun `shell view model answers nothing when bluetooth message is dismissed`() =
        runTest(dispatcher) {
            val bluetooth = BluetoothPrompter(gate, skipped)
            val shell = bluetoothShell(bluetooth)
            launch { bluetooth.onAction() }
            advanceUntilIdle()

            shell.dismissBluetooth()
            advanceUntilIdle()
            assertFalse(shell.uiState.value.explainingBluetooth)

            // The next FIND DEVICES, tap on a device or TRY AGAIN says why again.
            val again = launch { bluetooth.onAction() }
            advanceUntilIdle()

            assertTrue(shell.uiState.value.explainingBluetooth)
            verify(skipped, never()).skip(any())
            verifyBlocking(gate, never()) { request(AppPermission.Bluetooth) }
            again.cancel()
        }

    @Test
    fun `shell view model shows scan tab when notification is tapped`() =
        runTest(dispatcher) {
            whenever(core.models).thenReturn(MutableStateFlow(appModel()))
            val shell =
                ShellViewModel(core, LocationPrompter(gate, skipped), NotificationPrompter(gate, skipped), BluetoothPrompter(gate, skipped))

            shell.show(Tab.Scan)
            assertEquals(Tab.Scan, shell.requested.value)

            shell.shown()
            assertNull(shell.requested.value)
        }
}
