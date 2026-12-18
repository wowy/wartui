package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class SnapshotSettledTest {
    /** A call by name, and whether it is canceled. */
    private data class Call(
        val name: String,
        val canceled: Boolean = false,
    )

    private val live = Call("live")
    private val canceled = Call("canceled", canceled = true)
    private val finished = Call("finished")

    @Test
    fun `snapshot settled holds when each call is canceled or gone`() {
        assertTrue(snapshotSettled(listOf(canceled, finished), listOf(canceled), Call::canceled))
    }

    @Test
    fun `snapshot settled waits when a call is live and still there`() {
        assertFalse(snapshotSettled(listOf(canceled, live), listOf(canceled, live), Call::canceled))
    }

    @Test
    fun `snapshot settled ignores a call made after the snapshot`() {
        assertTrue(snapshotSettled(listOf(canceled), listOf(canceled, live), Call::canceled))
    }
}
