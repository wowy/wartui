package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.EnumSource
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
class NotificationPrompterTest {
    @Mock private lateinit var gate: PermissionGate

    private val state = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.NotAsked))

    /** Android's dialog answers [grant], which the gate then reads. */
    private fun dialogAnswers(grant: Grant) {
        whenever { gate.request(AppPermission.Notifications) }.doSuspendableAnswer {
            grant.also { state.value = state.value.copy(notifications = it) }
        }
    }

    @Test
    fun `notification prompter says why before asking when notifications were never asked`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            val prompter = NotificationPrompter(gate)

            val caller = launch { prompter.onAction() }
            advanceUntilIdle()

            assertTrue(prompter.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
            caller.cancel()
        }

    @Test
    fun `notification prompter asks and closes message when operator continues`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            dialogAnswers(Grant.Granted)
            val prompter = NotificationPrompter(gate)
            launch { prompter.onAction() }
            advanceUntilIdle()

            prompter.proceed()
            advanceUntilIdle()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate) { request(AppPermission.Notifications) }
        }

    @Test
    fun `notification prompter asks nothing for the process when operator answers not now`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            val prompter = NotificationPrompter(gate)
            launch { prompter.onAction() }
            advanceUntilIdle()

            prompter.notNow()
            advanceUntilIdle()
            assertFalse(prompter.explaining.value)

            // The next Start or UPDATE finds the grant still never asked.
            launch { prompter.onAction() }
            advanceUntilIdle()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `notification prompter says why again when android dialog was dismissed`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            // A dismissed dialog answers nothing: the gate still reads never asked.
            dialogAnswers(Grant.NotAsked)
            val prompter = NotificationPrompter(gate)
            launch { prompter.onAction() }
            advanceUntilIdle()
            prompter.proceed()
            advanceUntilIdle()

            val again = launch { prompter.onAction() }
            advanceUntilIdle()

            assertTrue(prompter.explaining.value)
            again.cancel()
        }

    @ParameterizedTest
    @EnumSource(Grant::class, names = ["Granted", "Denied", "DeniedForGood"])
    fun `notification prompter says and asks nothing when notifications were answered`(answered: Grant) =
        runTest {
            whenever(gate.state).thenReturn(state)
            state.value = state.value.copy(notifications = answered)
            val prompter = NotificationPrompter(gate)

            // Returns at once: nothing waits for an answer.
            prompter.onAction()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `notification prompter says why and asks once when actions repeat`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            dialogAnswers(Grant.Granted)
            val prompter = NotificationPrompter(gate)

            // Two quick actions while the message is up, then one after the grant.
            launch { prompter.onAction() }
            launch { prompter.onAction() }
            advanceUntilIdle()
            prompter.proceed()
            advanceUntilIdle()
            prompter.onAction()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate, times(1)) { request(AppPermission.Notifications) }
        }

    @Test
    fun `notification prompter closes message when waiting caller is cancelled`() =
        runTest {
            whenever(gate.state).thenReturn(state)
            val prompter = NotificationPrompter(gate)
            val caller = launch { prompter.onAction() }
            advanceUntilIdle()

            caller.cancel()
            advanceUntilIdle()
            // A late answer finds nothing waiting.
            prompter.proceed()
            advanceUntilIdle()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
        }
}
