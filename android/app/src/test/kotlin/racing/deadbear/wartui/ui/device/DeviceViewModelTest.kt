package racing.deadbear.wartui.ui.device

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class DeviceViewModelTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var gate: PermissionGate

    private val dispatcher = StandardTestDispatcher()

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun locationReads(grant: Grant) {
        whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, grant, Grant.Granted)))
    }

    @Test
    fun `device view model asks for bluetooth before it sends connect`() =
        runTest(dispatcher) {
            locationReads(Grant.Granted)
            // A refusal still connects: the core reports it, typed, from the radio stack.
            whenever { gate.request(AppPermission.Bluetooth) }.thenReturn(Grant.Denied)
            val device = DeviceViewModel(core, gate, LocationPrompter(gate))

            device.connect()
            advanceUntilIdle()

            // The order is the behavior: the system's request comes before the link is tried.
            inOrder(gate, core) {
                verifyBlocking(gate) { request(AppPermission.Bluetooth) }
                verify(core).send(WartuiIntent.Device(DeviceIntent.Connect(bridge = null)))
            }
        }

    @Test
    fun `device view model asks for location when connect is tapped`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            whenever { gate.request(AppPermission.Bluetooth) }.thenReturn(Grant.Granted)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val device = DeviceViewModel(core, gate, LocationPrompter(gate))

            device.connect()
            advanceUntilIdle()

            // Connect goes out first: the location dialog never holds the link back.
            inOrder(gate, core) {
                verifyBlocking(gate) { request(AppPermission.Bluetooth) }
                verify(core).send(WartuiIntent.Device(DeviceIntent.Connect(bridge = null)))
                verifyBlocking(gate) { request(AppPermission.Location) }
            }
        }

    @Test
    fun `device view model asks for location when simulate is tapped`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val device = DeviceViewModel(core, gate, LocationPrompter(gate))

            device.simulate()
            advanceUntilIdle()

            inOrder(gate, core) {
                verify(core).send(WartuiIntent.Device(DeviceIntent.Simulate(14u)))
                verifyBlocking(gate) { request(AppPermission.Location) }
            }
        }
}
