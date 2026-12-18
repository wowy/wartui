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
import org.mockito.kotlin.doAnswer
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class LocationPrompterTest {
    @Mock private lateinit var gate: PermissionGate

    @Mock private lateinit var skipped: SkippedMessages

    private val state = MutableStateFlow(PermissionState(Grant.Granted, Grant.NotAsked, Grant.Granted))

    private val held = MutableStateFlow<Set<AppPermission>>(emptySet())

    /** The prompter, over a gate reading [state] and a store reading [held]. */
    private fun prompter(): LocationPrompter {
        whenever(skipped.skipped).thenReturn(held)
        whenever(gate.state).thenReturn(state)
        return LocationPrompter(gate, skipped)
    }

    /** Android's dialog answers [grant], which the gate then reads. */
    private fun dialogAnswers(grant: Grant) {
        whenever { gate.request(AppPermission.Location) }.doSuspendableAnswer {
            grant.also { state.value = state.value.copy(location = it) }
        }
    }

    /** NO THANKS is kept, as the phone's store keeps it. */
    private fun skipHolds() {
        whenever(skipped.skip(AppPermission.Location)).doAnswer {
            held.value = held.value + AppPermission.Location
        }
    }

    @Test
    fun `location prompter says why before asking when location was never asked`() =
        runTest {
            val prompter = prompter()

            val caller = launch { prompter.onAction() }
            advanceUntilIdle()

            assertTrue(prompter.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
            caller.cancel()
        }

    @Test
    fun `location prompter asks and closes message when operator continues`() =
        runTest {
            val prompter = prompter()
            dialogAnswers(Grant.Granted)
            launch { prompter.onAction() }
            advanceUntilIdle()

            prompter.proceed()
            advanceUntilIdle()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate) { request(AppPermission.Location) }
        }

    @Test
    fun `location prompter keeps no thanks and asks nothing when operator answers no thanks`() =
        runTest {
            val prompter = prompter()
            skipHolds()
            launch { prompter.onAction() }
            advanceUntilIdle()

            prompter.noThanks()
            advanceUntilIdle()
            assertFalse(prompter.explaining.value)

            // The next Start, Map tab or REFRESH finds the grant still never asked.
            launch { prompter.onAction() }
            advanceUntilIdle()

            assertFalse(prompter.explaining.value)
            verify(skipped).skip(AppPermission.Location)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `location prompter keeps nothing and says why again when message is dismissed`() =
        runTest {
            val prompter = prompter()
            launch { prompter.onAction() }
            advanceUntilIdle()

            prompter.dismissed()
            advanceUntilIdle()
            assertFalse(prompter.explaining.value)

            val again = launch { prompter.onAction() }
            advanceUntilIdle()

            assertTrue(prompter.explaining.value)
            verify(skipped, never()).skip(any())
            verifyBlocking(gate, never()) { request(any()) }
            again.cancel()
        }

    @Test
    fun `location prompter says and asks nothing when location message is skipped`() =
        runTest {
            held.value = setOf(AppPermission.Location)
            // The skip is read first, so the gate is never read.
            whenever(skipped.skipped).thenReturn(held)
            val prompter = LocationPrompter(gate, skipped)

            // Returns at once: nothing waits for an answer.
            prompter.onAction()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `location prompter says why again when skipped messages are shown again`() =
        runTest {
            held.value = setOf(AppPermission.Location)
            val prompter = prompter()
            prompter.onAction()

            // Settings' SHOW SKIPPED MESSAGES AGAIN empties the store.
            held.value = emptySet()
            val caller = launch { prompter.onAction() }
            advanceUntilIdle()

            assertTrue(prompter.explaining.value)
            caller.cancel()
        }

    @Test
    fun `location prompter says why again when android dialog was dismissed`() =
        runTest {
            val prompter = prompter()
            // A dismissed dialog answers nothing: the gate still reads never asked.
            dialogAnswers(Grant.NotAsked)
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
    fun `location prompter says and asks nothing when location was answered`(answered: Grant) =
        runTest {
            state.value = state.value.copy(location = answered)
            val prompter = prompter()

            // Returns at once: nothing waits for an answer.
            prompter.onAction()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `location prompter says why and asks once when actions repeat`() =
        runTest {
            val prompter = prompter()
            dialogAnswers(Grant.Granted)

            // Two quick actions while the message is up, then one after the grant.
            launch { prompter.onAction() }
            launch { prompter.onAction() }
            advanceUntilIdle()
            prompter.proceed()
            advanceUntilIdle()
            prompter.onAction()

            assertFalse(prompter.explaining.value)
            verifyBlocking(gate, times(1)) { request(AppPermission.Location) }
        }

    @Test
    fun `location prompter closes message when waiting caller is cancelled`() =
        runTest {
            val prompter = prompter()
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
