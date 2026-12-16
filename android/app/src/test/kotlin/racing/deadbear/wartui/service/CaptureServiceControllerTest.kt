package racing.deadbear.wartui.service

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.doAnswer
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.deviceModel
import racing.deadbear.wartui.appcore.scanModel
import racing.deadbear.wartui.appcore.updateRunning
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.UpdateModel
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

    private val both = setOf(ServiceType.Location, ServiceType.ConnectedDevice)

    private val permissions = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.Granted))

    private val refused = MutableStateFlow(false)

    private fun TestScope.controller(models: MutableStateFlow<AppModel>) {
        whenever(starter.refused).thenReturn(refused)
        CaptureServiceController(models, permissions, starter, ServiceNotifier(models, poster), backgroundScope)
        runCurrent()
    }

    /** A start clears the refusal, as Android's starter does. */
    private fun startClearsRefusal() {
        doAnswer { refused.value = false }.whenever(starter).start(any())
    }

    @Test
    fun `capture service controller starts service when model wants keep alive`() =
        runTest {
            val models = MutableStateFlow(idle)
            controller(models)

            models.value = keptAlive(appModel(stage = Stage.WAITING_FOR_FIX))
            runCurrent()

            verify(starter).start(both)
        }

    @Test
    fun `capture service controller stops service when capture ends`() =
        runTest {
            val models = MutableStateFlow(capturing)
            controller(models)

            models.value = appModel(stage = Stage.SUMMARY)
            runCurrent()

            inOrder(starter) {
                verify(starter).start(both)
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

            verify(starter, times(1)).start(both)
        }

    @Test
    fun `capture service controller starts nothing when no type is permitted`() =
        runTest {
            // A simulated scan asks no Bluetooth, and here location was refused.
            permissions.value = PermissionState(Grant.NotAsked, Grant.Denied, Grant.Granted)
            controller(MutableStateFlow(capturing))

            verify(starter, never()).start(any())
        }

    @Test
    fun `capture service controller starts service when location is granted during the wait`() =
        runTest {
            // Start sends its intent before the location dialog answers.
            permissions.value = PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.Granted)
            controller(MutableStateFlow(keptAlive(appModel(stage = Stage.WAITING_FOR_FIX))))
            verify(starter, never()).start(any())

            permissions.value = permissions.value.copy(location = Grant.Granted)
            runCurrent()

            verify(starter).start(setOf(ServiceType.Location))
        }

    @Test
    fun `capture service controller stops notifying when the service is refused`() =
        runTest {
            val models = MutableStateFlow(capturing)
            controller(models)

            refused.value = true
            runCurrent()
            models.value = keptAlive(appModel(stage = Stage.SCANNING, scan = scanModel().copy(uniqueWifi = 9UL)))
            advanceTimeBy(30_000L)
            runCurrent()

            verify(starter).stop()
            // The first model's notice alone, posted before the refusal.
            verifyBlocking(poster, times(1)) { post(any()) }
        }

    @Test
    fun `capture service controller starts nothing again when types are unchanged after a refusal`() =
        runTest {
            startClearsRefusal()
            val models = MutableStateFlow(capturing)
            controller(models)

            refused.value = true
            runCurrent()
            // A grant the service types do not follow changes, and the capture goes on.
            permissions.value = permissions.value.copy(notifications = Grant.Denied)
            models.value = keptAlive(appModel(stage = Stage.SCANNING, scan = scanModel().copy(uniqueWifi = 9UL)))
            runCurrent()

            verify(starter, times(1)).start(any())
            verify(starter).stop()
        }

    @Test
    fun `capture service controller starts again when types change after a refusal`() =
        runTest {
            startClearsRefusal()
            controller(MutableStateFlow(capturing))

            refused.value = true
            runCurrent()
            permissions.value = permissions.value.copy(bluetooth = Grant.Denied)
            runCurrent()

            inOrder(starter) {
                verify(starter).start(both)
                verify(starter).stop()
                verify(starter).start(setOf(ServiceType.Location))
            }
        }

    @Test
    fun `capture service controller keeps service when link drops over usb`() =
        runTest {
            // Nothing is granted but the USB device, so the link's kind alone permits the service.
            permissions.value = PermissionState(Grant.NotAsked, Grant.Denied, Grant.Granted)
            val models = MutableStateFlow(overUsb(up = true))
            controller(models)

            models.value = overUsb(up = false)
            runCurrent()
            models.value = overUsb(up = true)
            runCurrent()

            verify(starter, times(1)).start(setOf(ServiceType.ConnectedDevice))
            verify(starter, never()).stop()
        }

    @Test
    fun `capture service controller starts service as connected device alone when updating`() =
        runTest {
            // Every grant is held, location's included: an update places nothing.
            val models = MutableStateFlow(idle)
            controller(models)

            models.value = updating()
            runCurrent()

            verify(starter).start(setOf(ServiceType.ConnectedDevice))
        }

    @Test
    fun `capture service controller stops service when update ends`() =
        runTest {
            val models = MutableStateFlow(updating())
            controller(models)

            models.value = idle
            runCurrent()

            inOrder(starter) {
                verify(starter).start(setOf(ServiceType.ConnectedDevice))
                verify(starter).stop()
            }
        }

    @Test
    fun `capture service controller notifies an update when the model has no capture and no step`() =
        runTest {
            // An update's model before its first step: the default scan model, and nothing running.
            controller(MutableStateFlow(keptAlive(appModel(stage = Stage.UPDATING))))

            verify(starter).start(setOf(ServiceType.ConnectedDevice))
            verifyBlocking(poster) { post(ServiceNotice.Update(title = null, text = null)) }
        }

    @Test
    fun `capture service controller primes notification before it starts service`() =
        runTest {
            val models = MutableStateFlow(idle)
            controller(models)

            models.value = updating()
            runCurrent()

            inOrder(poster, starter) {
                verify(poster).prime(ServiceNotice.Update(title = "updating 13 nodes", text = "0 of 13 done, 41%"))
                verify(starter).start(setOf(ServiceType.ConnectedDevice))
            }
        }

    private fun updating() =
        keptAlive(
            appModel(
                stage = Stage.UPDATING,
                device = deviceModel(update = UpdateModel(offer = null, running = updateRunning(), outcome = null)),
            ),
        )

    private fun overUsb(up: Boolean) =
        capturing.copy(link = LinkModel(LinkOver.USB, up, TextLine(if (up) "USB 44:C0 up" else "link down", Tone.TEXT)))

    private fun keptAlive(model: AppModel) = model.copy(wants = Wants(location = true, keepAlive = true))
}
