package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

class AwaitSettledTest {
    @Test
    fun `await settled returns true when the check passes`() =
        runTest {
            val settled = awaitSettled({ testScheduler.currentTime >= 300 }, every = 10.milliseconds, within = 5.seconds)

            assertTrue(settled)
            assertEquals(300, testScheduler.currentTime)
        }

    @Test
    fun `await settled gives up at its bound when the check never passes`() =
        runTest {
            val settled = awaitSettled({ false }, every = 10.milliseconds, within = 5.seconds)

            assertFalse(settled)
            assertEquals(5_000, testScheduler.currentTime)
        }
}
