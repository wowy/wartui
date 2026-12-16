package racing.deadbear.wartui.platform.store

import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.api.io.TempDir
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.never
import org.mockito.kotlin.verify
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.SettingsException
import java.io.File

@ExtendWith(MockitoExtension::class)
class SettingsGateTest {
    /** Stands in for the binding's `Settings`, which a JVM test cannot construct. */
    @Mock private lateinit var boot: Boot<String>

    @Mock private lateinit var secrets: ClearableSecrets

    @Mock private lateinit var core: AppCore

    @TempDir
    lateinit var dir: File

    private val file: File get() = File(dir, "wartui.toml")

    private val malformed = SettingsException.Malformed("wartui.toml", "line 1, column 8")

    @Test
    fun `settings gate starts no app core when settings cannot be opened`() =
        runTest {
            whenever(boot.settings()).thenThrow(malformed)
            val gate = SettingsGate(file, secrets, boot, StandardTestDispatcher(testScheduler))

            gate.open()

            // Defaults in their place would drop the operator's excluded networks.
            assertEquals(SettingsGateState.Refused(malformed), gate.state.value)
            verify(boot, never()).core(any())
        }

    @Test
    fun `settings gate moves file aside when reset is confirmed`() =
        runTest {
            file.writeText("[device\n")
            whenever(boot.settings()).thenThrow(malformed).thenReturn("defaults")
            whenever(boot.core("defaults")).thenReturn(core)
            val gate = SettingsGate(file, secrets, boot, StandardTestDispatcher(testScheduler))
            gate.open()

            gate.reset()

            assertFalse(file.exists())
            assertEquals("[device\n", File(dir, "wartui.toml.bad").readText())
            verify(secrets).clear()
            assertSame(core, (gate.state.value as? SettingsGateState.Open)?.core)
        }

    @Test
    fun `settings gate starts one core when reset is confirmed twice`() =
        runTest {
            whenever(boot.settings()).thenThrow(malformed).thenReturn("defaults")
            whenever(boot.core("defaults")).thenReturn(core)
            val gate = SettingsGate(file, secrets, boot, StandardTestDispatcher(testScheduler))
            gate.open()

            // Two quick confirms: each core is a radio of its own.
            val first = launch { gate.reset() }
            val second = launch { gate.reset() }
            joinAll(first, second)

            verify(boot).core("defaults")
            verify(secrets).clear()
            assertSame(core, (gate.state.value as? SettingsGateState.Open)?.core)
        }
}
