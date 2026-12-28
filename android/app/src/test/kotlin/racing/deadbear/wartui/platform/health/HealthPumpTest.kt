package racing.deadbear.wartui.platform.health

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.EnumSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class HealthPumpTest {
    @Mock private lateinit var battery: BatterySource

    @Mock private lateinit var sink: HealthSink

    @Test
    fun `health pump sets nothing when no bridge is connected`() =
        runTest {
            HealthPump(HealthReader(battery), sink, MutableStateFlow(appModel()), backgroundScope)

            advanceTimeBy(60_000L)

            verifyNoInteractions(battery, sink)
        }

    @ParameterizedTest
    @EnumSource(Stage::class, names = ["WAITING_FOR_FIX", "SCANNING", "STOPPING"])
    fun `health pump reads health when a capture runs with no device`(stage: Stage) =
        runTest {
            whenever(battery.currentNow()).thenReturn(Int.MIN_VALUE)
            whenever(battery.capacity()).thenReturn(80)
            val models = MutableStateFlow(appModel(stage = stage))
            HealthPump(HealthReader(battery), sink, models, backgroundScope)

            // At once, then every ten seconds.
            advanceTimeBy(15_000L)
            verify(sink, times(2)).set(any())

            // Its summary has nothing to carry it.
            models.value = appModel(stage = Stage.SUMMARY)
            advanceTimeBy(60_000L)
            verify(sink, times(2)).set(any())
        }

    @Test
    fun `health pump reads health when a device is connected and no capture runs`() =
        runTest {
            whenever(battery.currentNow()).thenReturn(Int.MIN_VALUE)
            whenever(battery.capacity()).thenReturn(80)
            val link = LinkModel(LinkOver.BLUETOOTH, up = true, line = TextLine("BT 44:C0 up", Tone.OK))
            HealthPump(HealthReader(battery), sink, MutableStateFlow(appModel(stage = Stage.IDLE, link = link)), backgroundScope)

            advanceTimeBy(5_000L)

            verify(sink).set(any())
        }
}
