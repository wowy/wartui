package racing.deadbear.wartui.platform.health

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.verifyNoInteractions
import racing.deadbear.wartui.appcore.appModel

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
}
