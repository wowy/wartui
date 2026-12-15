package racing.deadbear.wartui.platform.usb

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PermissionAnswersTest {
    private val answers = PermissionAnswers(THIS_RUN)

    @Test
    fun `permission answers pass on an answer under this run's identifier`() =
        runTest {
            val asked = async { answers.await(PLUG) {} }
            runCurrent()

            answers.answer(THIS_RUN, PLUG, granted = true)

            assertTrue(asked.await())
        }

    @Test
    fun `permission answers drop an answer when it is under an earlier run's identifier`() =
        runTest {
            val asked = async { answers.await(PLUG) {} }
            runCurrent()

            answers.answer(EARLIER_RUN, PLUG, granted = true)
            runCurrent()
            assertTrue(asked.isActive)

            answers.answer(THIS_RUN, PLUG, granted = false)
            assertFalse(asked.await())
        }

    @Test
    fun `permission answers pass on an answer when it carries no identifier`() =
        runTest {
            val asked = async { answers.await(PLUG) {} }
            runCurrent()

            answers.answer(null, PLUG, granted = false)

            assertFalse(asked.await())
        }

    @Test
    fun `permission answers drop an answer when it is for another plug`() =
        runTest {
            val asked = async { answers.await(PLUG) {} }
            runCurrent()

            answers.answer(THIS_RUN, PLUG + 1, granted = true)
            runCurrent()

            assertTrue(asked.isActive)
            asked.cancel()
        }

    private companion object {
        const val PLUG = 1
        const val THIS_RUN = "this run"
        const val EARLIER_RUN = "an earlier run"
    }
}
