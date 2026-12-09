package racing.deadbear.wartui.appcore

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.core.Stage

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class ModelRepositoryTest {
    @Mock private lateinit var handle: CoreHandle

    @Test
    fun `model repository asks for next model after last seq`() =
        runTest {
            val idle = appModel(stage = Stage.IDLE)
            whenever(handle.model()).thenReturn(numbered(3UL))
            whenever { handle.nextModel(3UL) }.thenReturn(numbered(5UL, idle))
            whenever { handle.nextModel(5UL) }.thenReturn(null)

            val repository = ModelRepository(handle, this, StandardTestDispatcher(testScheduler))
            advanceUntilIdle()

            assertEquals(idle, repository.models.value)
            verifyBlocking(handle) { nextModel(5UL) }
        }

    @Test
    fun `model repository ends when stream ends`() =
        runTest {
            whenever(handle.model()).thenReturn(numbered(1UL))
            whenever { handle.nextModel(1UL) }.thenReturn(null)

            val repository = ModelRepository(handle, this, StandardTestDispatcher(testScheduler))
            advanceUntilIdle()

            assertTrue(repository.job.isCompleted, "the repository still follows a core that shut down")
        }
}
