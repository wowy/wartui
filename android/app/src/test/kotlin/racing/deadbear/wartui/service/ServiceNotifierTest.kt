package racing.deadbear.wartui.service

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.times
import org.mockito.kotlin.verifyBlocking
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.deviceModel
import racing.deadbear.wartui.appcore.scanModel
import racing.deadbear.wartui.appcore.updateRunning
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.UpdateModel
import racing.deadbear.wartui.core.UpdateRunning

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class ServiceNotifierTest {
    @Mock private lateinit var poster: NoticePoster

    private fun scanning(
        uniqueWifi: ULong,
        bluetooth: Boolean = true,
    ): AppModel =
        appModel(
            stage = Stage.SCANNING,
            scan =
                scanModel().copy(
                    headline = TextLine(if (bluetooth) "scan wifi + bt" else "scan wifi", Tone.OK),
                    position = TextLine("pos (phone) ±4 m", Tone.OK),
                    noticePosition = "pos ±4 m",
                    scansBluetooth = bluetooth,
                    uniqueWifi = uniqueWifi,
                    uniqueBluetooth = 312UL,
                ),
        )

    private fun updating(running: UpdateRunning?): AppModel =
        appModel(
            stage = Stage.UPDATING,
            device = deviceModel(update = UpdateModel(offer = null, running = running, outcome = null)),
        )

    private fun nodesStep(noticeLine: String): AppModel =
        updating(updateRunning(step = TextLine("updating 7 nodes", Tone.HINT), noticeLine = noticeLine))

    @Test
    fun `notification text carries count and position when scanning`() {
        val notice = serviceNotice(scanning(1204UL))

        assertEquals(
            ServiceNotice.Capture(title = "scan wifi + bt", uniqueWifi = 1204UL, uniqueBluetooth = 312UL, position = "pos ±4 m"),
            notice,
        )
    }

    @Test
    fun `notification leaves bluetooth count out when only wifi is scanned`() {
        // The model carries a Bluetooth count either way; the plan decides whether it is shown.
        val notice = serviceNotice(scanning(1204UL, bluetooth = false))

        assertEquals(
            ServiceNotice.Capture(title = "scan wifi", uniqueWifi = 1204UL, uniqueBluetooth = null, position = "pos ±4 m"),
            notice,
        )
    }

    @Test
    fun `notification takes step and line from the core when updating`() {
        val notice = serviceNotice(nodesStep("2 of 7 done, 41%"))

        assertEquals(ServiceNotice.Update(title = "updating 7 nodes", text = "2 of 7 done, 41%"), notice)
    }

    @Test
    fun `notification holds neither step nor line when update has nothing running`() {
        assertEquals(ServiceNotice.Update(title = null, text = null), serviceNotice(updating(running = null)))
    }

    @Test
    fun `notification opens scan tab and offers stop when capturing`() {
        val notice = serviceNotice(scanning(1UL))

        assertEquals(NotificationTap.Scan, notice.tap)
        assertEquals(NotificationTap.Stop, notice.stop)
    }

    @Test
    fun `notification opens device tab and offers no stop when updating`() {
        val notice = serviceNotice(nodesStep("2 of 7 done, 41%"))

        assertEquals(NotificationTap.Device, notice.tap)
        assertNull(notice.stop)
    }

    @Test
    fun `notification updates at most once in five seconds`() =
        runTest {
            val models = MutableStateFlow(scanning(1UL))
            backgroundScope.launch { ServiceNotifier(models, poster).run() }
            runCurrent()

            // Two more within the five seconds: only the latest is posted, once they are up.
            advanceTimeBy(1_000L)
            models.value = scanning(2UL)
            advanceTimeBy(1_000L)
            models.value = scanning(3UL)
            advanceTimeBy(2_900L)
            runCurrent()
            verifyBlocking(poster, times(1)) { post(serviceNotice(scanning(1UL))) }

            advanceTimeBy(200L)
            runCurrent()

            val posted = argumentCaptor<ServiceNotice>()
            verifyBlocking(poster, times(2)) { post(posted.capture()) }
            assertEquals(listOf(1UL, 3UL), posted.allValues.map { (it as ServiceNotice.Capture).uniqueWifi })
        }

    @Test
    fun `notification updates at most once in five seconds when updating`() =
        runTest {
            val models = MutableStateFlow(nodesStep("2 of 7 done, 10%"))
            backgroundScope.launch { ServiceNotifier(models, poster).run() }
            runCurrent()

            // Two more percents within the five seconds: only the latest is posted, once they are up.
            advanceTimeBy(1_000L)
            models.value = nodesStep("2 of 7 done, 20%")
            advanceTimeBy(1_000L)
            models.value = nodesStep("2 of 7 done, 30%")
            advanceTimeBy(2_900L)
            runCurrent()
            verifyBlocking(poster, times(1)) { post(serviceNotice(nodesStep("2 of 7 done, 10%"))) }

            advanceTimeBy(200L)
            runCurrent()

            val posted = argumentCaptor<ServiceNotice>()
            verifyBlocking(poster, times(2)) { post(posted.capture()) }
            assertEquals(
                listOf(
                    ServiceNotice.Update(title = "updating 7 nodes", text = "2 of 7 done, 10%"),
                    ServiceNotice.Update(title = "updating 7 nodes", text = "2 of 7 done, 30%"),
                ),
                posted.allValues,
            )
        }
}
