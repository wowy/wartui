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
import kotlin.time.Duration.Companion.milliseconds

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
        streets.askAgain()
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

    private fun TestScope.passBound() {
        advanceTimeBy(FailedStreets.HIDDEN_WITHIN)
        runCurrent()
    }

    @Test
    fun `failed streets does nothing on a return when no tile has failed`() =
        runTest {
            val streets = streets()

            streets.askAgain()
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

            streets.askAgain()

            verifyNoInteractions(layers)
        }

    @Test
    fun `failed streets asks again when another tile fails before the next return`() =
        runTest {
            val streets = hidden()
            repeat(2) { streets.frame() }
            streets.failed()

            streets.askAgain()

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
            // Hiding at every late frame would keep a slow map blinking: the next return tries again.
            clearInvocations(layers)
            streets.frame()
            verifyNoInteractions(layers)
            streets.askAgain()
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

            streets.askAgain()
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
            streets.askAgain()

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

            streets.askAgain()
            streets.frame()
            passBound()

            verify(layers).all()
            verifyNoMoreInteractions(layers)
        }
}
