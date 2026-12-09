package racing.deadbear.wartui.service

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.scanModel
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.Wants
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class CaptureServiceControllerTest {
    @Mock private lateinit var starter: ServiceStarter

    @Mock private lateinit var poster: NoticePoster

    private val idle = appModel(stage = Stage.IDLE)

    private val capturing = keptAlive(appModel(stage = Stage.SCANNING))

    private val permissions = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.Granted))

    private fun TestScope.controller(models: MutableStateFlow<AppModel>) {
        CaptureServiceController(models, permissions, starter, CaptureNotifier(models, poster), backgroundScope)
        runCurrent()
    }

    @Test
    fun `capture service controller starts service when model wants keep alive`() =
        runTest {
            val models = MutableStateFlow(idle)
            controller(models)

            models.value = keptAlive(appModel(stage = Stage.WAITING_FOR_FIX))
            runCurrent()

            verify(starter).start(setOf(ServiceType.Location, ServiceType.ConnectedDevice))
        }

    @Test
    fun `capture service controller stops service when capture ends`() =
        runTest {
            val models = MutableStateFlow(capturing)
            controller(models)

            models.value = appModel(stage = Stage.SUMMARY)
            runCurrent()

            inOrder(starter) {
                verify(starter).start(setOf(ServiceType.Location, ServiceType.ConnectedDevice))
                verify(starter).stop()
            }
        }

    @Test
    fun `capture service controller starts once when models repeat`() =
        runTest {
            val models = MutableStateFlow(capturing)
            controller(models)

            // A capture publishes a model on every change; each still wants keeping alive.
            for (count in 1UL..5UL) {
                models.value = keptAlive(appModel(stage = Stage.SCANNING, scan = scanModel().copy(uniqueWifi = count)))
                runCurrent()
            }

            verify(starter, times(1)).start(setOf(ServiceType.Location, ServiceType.ConnectedDevice))
        }

    @Test
    fun `capture service controller starts nothing when no type is permitted`() =
        runTest {
            // A simulated scan asks no Bluetooth, and here location was refused.
            permissions.value = PermissionState(Grant.NotAsked, Grant.Denied, Grant.Granted)
            controller(MutableStateFlow(capturing))

            verifyNoInteractions(starter)
        }

    @Test
    fun `capture service controller starts service when location is granted during the wait`() =
        runTest {
            // Start sends its intent before the location dialog answers.
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.Granted)
            controller(MutableStateFlow(keptAlive(appModel(stage = Stage.WAITING_FOR_FIX))))
            verifyNoInteractions(starter)

            permissions.value = permissions.value.copy(location = Grant.Granted)
            runCurrent()

            verify(starter).start(setOf(ServiceType.Location))
        }

    @Test
    fun `capture service types leave location out when it is not granted`() {
        val types = serviceTypes(PermissionState(Grant.Granted, Grant.Denied, Grant.Granted))

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }

    @Test
    fun `capture service types leave location out when only approximate is granted`() {
        // The feed refuses an approximate fix, so the grant keeps nothing alive.
        val types = serviceTypes(PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true))

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }

    private fun keptAlive(model: AppModel) = model.copy(wants = Wants(location = true, keepAlive = true))
}
