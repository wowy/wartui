package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.clearInvocations
import org.mockito.kotlin.eq
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.verifyNoMoreInteractions
import org.mockito.kotlin.whenever
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class FailedStreetsTest {
    @Mock private lateinit var layers: StreetsLayers

    /** A layer with no start zoom of its own, one the style hides, and one with a start zoom. */
    private val roads = StreetsLayer("roads", visible = true, minZoom = Float.NEGATIVE_INFINITY)
    private val unseen = StreetsLayer("unseen", visible = false, minZoom = 2f)
    private val names = StreetsLayer("names", visible = true, minZoom = 4f)
    private val never = NEVER_ZOOM.toFloat()

    private fun TestScope.streets() = FailedStreets(layers, backgroundScope)

    /** A tile failed and the network returned, so the streets are hidden. */
    private fun TestScope.hidden(): FailedStreets {
        whenever(layers.all()).thenReturn(listOf(roads, unseen, names))
        val streets = streets()
        streets.failed()
        streets.returned()
        verifyHidden()
        clearInvocations(layers)
        return streets
    }

    private fun verifyHidden() {
        verify(layers).startAt("roads", never)
        verify(layers).startAt("names", never)
        verify(layers, never()).startAt(eq("unseen"), any())
    }

    private fun verifyRestored(times: Int = 1) {
        verify(layers, times(times)).startAt("roads", Float.NEGATIVE_INFINITY)
        verify(layers, times(times)).startAt("names", 4f)
    }

    private fun verifyStillHidden() = verify(layers, never()).startAt(any(), any())

    private fun TestScope.pass(time: Duration) {
        advanceTimeBy(time)
        runCurrent()
    }

    private fun TestScope.passBound() = pass(FailedStreets.HIDDEN_WITHIN)

    /** The network returned with nothing failed. */
    private fun TestScope.returned(): FailedStreets {
        val streets = streets()
        streets.returned()
        verifyNoInteractions(layers)
        whenever(layers.all()).thenReturn(listOf(roads, unseen, names))
        return streets
    }

    /** Checks that the map is asked [wait] from now and not before, and lets the ask run its course. */
    private fun TestScope.verifyAskedAfter(
        streets: FailedStreets,
        wait: Duration,
    ) {
        clearInvocations(layers)
        pass(wait - 1.milliseconds)
        verifyNoInteractions(layers)
        pass(1.milliseconds)
        verifyHidden()
        repeat(2) { streets.frame() }
        clearInvocations(layers)
    }

    @Test
    fun `failed streets does nothing on a return when no tile has failed`() =
        runTest {
            val streets = streets()

            streets.returned()
            streets.frame()

            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets does nothing when a tile fails and no network returns`() =
        runTest {
            val streets = streets()

            streets.failed()
            streets.frame()

            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets shows the layers again on the second frame after a return`() =
        runTest {
            val streets = hidden()

            // It may have been under way before the layers were hidden.
            streets.frame()
            verify(layers).repaint()
            verifyStillHidden()
            streets.frame()
            verifyRestored()

            // The bound of a try that ended does nothing.
            passBound()
            streets.frame()
            verifyNoMoreInteractions(layers)
        }

    @Test
    fun `failed streets leaves a layer alone when the style does not show it`() =
        runTest {
            val streets = hidden()
            repeat(2) { streets.frame() }

            verifyRestored()
            verify(layers, never()).startAt(eq("unseen"), any())
        }

    @Test
    fun `failed streets asks once when the network returns twice after one failure`() =
        runTest {
            val streets = hidden()
            // Reported late, of a tile the map lets go of all the same.
            streets.failed()
            repeat(2) { streets.frame() }
            clearInvocations(layers)

            streets.returned()

            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets asks again when another tile fails before the next return`() =
        runTest {
            val streets = hidden()
            repeat(2) { streets.frame() }
            streets.failed()

            streets.returned()

            verifyHidden()
        }

    @Test
    fun `failed streets shows the layers again at the bound when the second frame never comes`() =
        runTest {
            val streets = hidden()
            streets.frame()
            advanceTimeBy(FailedStreets.HIDDEN_WITHIN - 1.milliseconds)
            runCurrent()
            verifyStillHidden()

            advanceTimeBy(1.milliseconds)
            runCurrent()

            verifyRestored()
            // Hiding at every late frame would keep a slow map blinking: a delayed ask tries again.
            clearInvocations(layers)
            streets.frame()
            verifyNoInteractions(layers)
            pass(1.seconds)
            verifyHidden()
        }

    @Test
    fun `failed streets starts over at the next frame when the map drew none in the bound`() =
        runTest {
            val streets = hidden()
            passBound()
            verifyRestored()

            streets.frame()

            verifyHidden()
            repeat(2) { streets.frame() }
            verifyRestored(times = 2)
        }

    @Test
    fun `failed streets hides nothing twice when a second network returns in the middle`() =
        runTest {
            val streets = hidden()
            streets.frame()

            streets.returned()
            streets.frame()

            val order = inOrder(layers)
            order.verify(layers).repaint()
            order.verify(layers).startAt("roads", Float.NEGATIVE_INFINITY)
            order.verify(layers).startAt("names", 4f)
            verifyNoMoreInteractions(layers)
        }

    @Test
    fun `failed streets leaves the next style alone when the style goes in the middle`() =
        runTest {
            val streets = hidden()
            streets.frame()
            clearInvocations(layers)

            // A release drops the style too.
            streets.styleGone()
            passBound()
            streets.frame()
            streets.returned()

            // The next style's layers start shown and its tiles unasked.
            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets waits for no frame when the basemap has no layer to hide`() =
        runTest {
            // The grid basemap has none at all, and this one shows none.
            whenever(layers.all()).thenReturn(listOf(unseen))
            val streets = streets()
            streets.failed()

            streets.returned()
            streets.frame()
            passBound()

            verify(layers).all()
            verifyNoMoreInteractions(layers)
        }

    @Test
    fun `failed streets asks a moment after a tile fails when the network had returned before`() =
        runTest {
            val streets = returned()
            // A request from the dead spot, timed out.
            pass(10.seconds)

            streets.failed()

            verifyAskedAfter(streets, 1.seconds)
        }

    @Test
    fun `failed streets waits longer each time when the tiles fail again after an ask`() =
        runTest {
            val streets = returned()

            for (wait in listOf(1, 2, 4, 8, 16, 16)) {
                streets.failed()
                verifyAskedAfter(streets, wait.seconds)
            }
        }

    @Test
    fun `failed streets asks once when a view's tiles fail together`() =
        runTest {
            val streets = returned()
            repeat(3) { streets.failed() }
            pass(500.milliseconds)
            streets.failed()

            verifyAskedAfter(streets, 500.milliseconds)
            pass(FailedStreets.ASKS_WITHIN)

            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets asks no more when the tiles load after an ask`() =
        runTest {
            val streets = returned()
            streets.failed()
            verifyAskedAfter(streets, 1.seconds)

            pass(FailedStreets.ASKS_WITHIN)
            streets.frame()

            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets waits for the next return when a tile fails past the window`() =
        runTest {
            val streets = returned()
            pass(FailedStreets.ASKS_WITHIN)

            streets.failed()
            pass(FailedStreets.ASKS_WITHIN)
            streets.frame()
            verifyNoInteractions(layers)

            streets.returned()
            verifyHidden()
        }

    @Test
    fun `failed streets still asks when the window ends before the delay does`() =
        runTest {
            val streets = returned()
            pass(FailedStreets.ASKS_WITHIN - 500.milliseconds)

            streets.failed()

            verifyAskedAfter(streets, 1.seconds)
        }

    @Test
    fun `failed streets starts the delays and the window over when another network returns`() =
        runTest {
            val streets = returned()
            for (wait in listOf(1, 2, 4)) {
                streets.failed()
                verifyAskedAfter(streets, wait.seconds)
            }
            pass(40.seconds)
            streets.returned()
            // Past the first return's window.
            pass(30.seconds)

            streets.failed()

            verifyAskedAfter(streets, 1.seconds)
        }

    @Test
    fun `failed streets asks at once and once when a network returns with an ask waiting`() =
        runTest {
            val streets = returned()
            streets.failed()
            pass(500.milliseconds)

            streets.returned()

            verifyHidden()
            repeat(2) { streets.frame() }
            clearInvocations(layers)
            pass(FailedStreets.ASKS_WITHIN)
            verifyNoInteractions(layers)
        }

    /** A style load and a release both drop the style. */
    @Test
    fun `failed streets drops the ask and the window when the style goes with an ask waiting`() =
        runTest {
            val streets = streets()
            streets.returned()
            streets.failed()

            streets.styleGone()
            pass(2.seconds)
            // The next style's own failure, with no return since.
            streets.failed()
            pass(FailedStreets.ASKS_WITHIN)

            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets asks at once and keeps the window when the overlay goes off`() =
        runTest {
            val streets = returned()
            streets.failed()

            streets.askAgain()

            verifyHidden()
            repeat(2) { streets.frame() }
            streets.failed()
            verifyAskedAfter(streets, 2.seconds)
        }

    @Test
    fun `failed streets asks at once when the overlay goes off with no return before`() =
        runTest {
            whenever(layers.all()).thenReturn(listOf(roads, unseen, names))
            val streets = streets()
            streets.failed()

            streets.askAgain()

            verifyHidden()
            repeat(2) { streets.frame() }
            clearInvocations(layers)
            streets.failed()
            pass(FailedStreets.ASKS_WITHIN)
            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets waits for a frame and not a delay when the map drew none in the bound`() =
        runTest {
            val streets = hidden()
            passBound()
            clearInvocations(layers)

            streets.failed()
            pass(FailedStreets.ASKS_WITHIN)
            verifyNoInteractions(layers)

            streets.frame()
            verifyHidden()
        }
}
