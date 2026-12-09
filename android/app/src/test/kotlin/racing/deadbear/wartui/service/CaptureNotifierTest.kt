package racing.deadbear.wartui.service

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.times
import org.mockito.kotlin.verifyBlocking
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.scanModel
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class CaptureNotifierTest {
    @Mock private lateinit var poster: NoticePoster

    private fun scanning(uniqueWifi: ULong): AppModel =
        appModel(
            stage = Stage.SCANNING,
            scan =
                scanModel().copy(
                    headline = TextLine("scan wifi +bt N3", Tone.OK),
                    position = TextLine("pos phone, 4 m", Tone.OK),
                    uniqueWifi = uniqueWifi,
                ),
        )

    @Test
    fun `notification text carries count and position when scanning`() {
        val notice = captureNotice(scanning(1204UL))

        assertEquals(CaptureNotice(title = "scan wifi +bt N3", uniqueWifi = 1204UL, position = "pos phone, 4 m"), notice)
    }

    @Test
    fun `notification updates at most once in five seconds`() =
        runTest {
            val models = MutableStateFlow(scanning(1UL))
            backgroundScope.launch { CaptureNotifier(models, poster).run() }
            runCurrent()

            // Two more within the five seconds: only the latest is posted, once they are up.
            advanceTimeBy(1_000L)
            models.value = scanning(2UL)
            advanceTimeBy(1_000L)
            models.value = scanning(3UL)
            advanceTimeBy(2_900L)
            runCurrent()
            verifyBlocking(poster, times(1)) { post(captureNotice(scanning(1UL))) }

            advanceTimeBy(200L)
            runCurrent()

            val posted = argumentCaptor<CaptureNotice>()
            verifyBlocking(poster, times(2)) { post(posted.capture()) }
            assertEquals(listOf(1UL, 3UL), posted.allValues.map { it.uniqueWifi })
        }
}
