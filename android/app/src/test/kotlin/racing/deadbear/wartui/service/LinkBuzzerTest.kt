package racing.deadbear.wartui.service

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.scanModel
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.platform.prefs.DefaultPhonePrefs

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class LinkBuzzerTest {
    @Mock private lateinit var buzz: Buzz

    private val prefs = DefaultPhonePrefs()

    private fun model(
        stage: Stage,
        up: Boolean,
        uniqueWifi: ULong = 0UL,
    ): AppModel =
        appModel(
            stage = stage,
            link = LinkModel(kind = LinkOver.BLUETOOTH, up = up, line = TextLine(if (up) "device connected" else "link down", Tone.OK)),
            scan = scanModel().copy(uniqueWifi = uniqueWifi),
        )

    /** Each model in turn, as the app core publishes them. */
    private fun TestScope.follow(vararg models: AppModel) {
        val flow = MutableStateFlow(models.first())
        LinkBuzzer(flow, prefs, buzz, backgroundScope)
        runCurrent()
        for (model in models.drop(1)) {
            flow.value = model
            runCurrent()
        }
    }

    @Test
    fun `link buzzer vibrates once when link drops during a capture`() =
        runTest {
            follow(
                model(Stage.SCANNING, up = true),
                model(Stage.SCANNING, up = false),
                // The core goes on publishing while the link stays down.
                model(Stage.SCANNING, up = false, uniqueWifi = 1UL),
                model(Stage.SCANNING, up = false, uniqueWifi = 2UL),
            )

            verify(buzz, times(1)).drop()
            verify(buzz, never()).back()
        }

    @Test
    fun `link buzzer vibrates when link returns`() =
        runTest {
            follow(
                model(Stage.WAITING_FOR_FIX, up = true),
                model(Stage.WAITING_FOR_FIX, up = false),
                model(Stage.WAITING_FOR_FIX, up = true),
            )

            verify(buzz).drop()
            verify(buzz).back()
        }

    @Test
    fun `link buzzer stays quiet when no capture runs`() =
        runTest {
            follow(
                model(Stage.IDLE, up = true),
                model(Stage.IDLE, up = false),
                model(Stage.NO_BRIDGE, up = false),
                model(Stage.IDLE, up = true),
                model(Stage.UPDATING, up = true),
                model(Stage.UPDATING, up = false),
                // A capture whose first model finds the link down is no drop.
                model(Stage.SCANNING, up = false),
            )

            verifyNoInteractions(buzz)
        }

    @Test
    fun `link buzzer stays quiet when preference is off`() =
        runTest {
            prefs.update { it.copy(vibrateOnLinkDrop = false) }

            follow(
                model(Stage.SCANNING, up = true),
                model(Stage.SCANNING, up = false),
                model(Stage.SCANNING, up = true),
            )

            verifyNoInteractions(buzz)
        }
}
