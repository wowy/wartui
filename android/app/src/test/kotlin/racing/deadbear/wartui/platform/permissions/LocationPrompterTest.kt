package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class LocationPrompterTest {
    @Mock private lateinit var gate: PermissionGate

    private val state = MutableStateFlow(PermissionState(Grant.Granted, Grant.NotAsked, Grant.Granted))

    @Test
    fun `location prompter asks when operator acts and location was never asked`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)

            LocationPrompter(gate).onAction()

            verifyBlocking(gate) { request(AppPermission.Location) }
        }

    @Test
    fun `location prompter asks once when actions repeat`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            val answer = CompletableDeferred<Grant>()
            whenever { gate.request(AppPermission.Location) }.doSuspendableAnswer {
                answer.await().also { state.value = state.value.copy(location = it) }
            }
            val prompter = LocationPrompter(gate)

            // Two quick taps while the system's dialog is up, then one after it is answered.
            launch { prompter.onAction() }
            launch { prompter.onAction() }
            advanceUntilIdle()
            answer.complete(Grant.Denied)
            advanceUntilIdle()
            prompter.onAction()

            verifyBlocking(gate, times(1)) { request(AppPermission.Location) }
        }

    @Test
    fun `location prompter asks nothing when location was already answered`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            val prompter = LocationPrompter(gate)

            // After a refusal the Scan tab's remedy is the way back, not the next action.
            for (answered in listOf(Grant.Granted, Grant.Denied, Grant.DeniedForGood)) {
                state.value = state.value.copy(location = answered)
                prompter.onAction()
            }

            verifyBlocking(gate, never()) { request(any()) }
        }
}
