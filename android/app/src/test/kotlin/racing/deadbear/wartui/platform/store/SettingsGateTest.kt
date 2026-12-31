package racing.deadbear.wartui.platform.store

import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import racing.deadbear.wartui.appcore.AppCore

@ExtendWith(MockitoExtension::class)
class SettingsGateTest {
    @Mock private lateinit var core: AppCore

    private var starts = 0

    private fun TestScope.gate() =
        SettingsGate(StandardTestDispatcher(testScheduler)) {
            starts += 1
            core
        }

    @Test
    fun `settings gate hands over app core when settings open`() =
        runTest {
            val gate = gate()
            assertEquals(SettingsGateState.Opening, gate.state.value)

            gate.open()

            assertEquals(SettingsGateState.Open(core), gate.state.value)
            assertSame(core, gate.opened())
        }

    @Test
    fun `settings gate starts one core when opened twice`() =
        runTest {
            val gate = gate()

            // Each core is a radio of its own.
            joinAll(launch { gate.open() }, launch { gate.open() })

            assertEquals(1, starts)
        }
}
