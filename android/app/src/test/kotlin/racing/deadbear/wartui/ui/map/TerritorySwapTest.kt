package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.clearInvocations
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.verifyNoMoreInteractions
import kotlin.time.Duration.Companion.milliseconds

@ExtendWith(MockitoExtension::class)
class TerritorySwapTest {
    @Mock private lateinit var layers: TerritoryLayers

    private fun tiles(revision: ULong) = TerritoryTiles(revision, drawZoom = 6.0, mergeZoom = 7.5, tileMaxZoom = 14)

    private fun tile(n: Int) = TileId(x = n, y = n, z = 7, wrap = 0, overscaledZ = 7)

    /** A swap on a loaded style. */
    private fun TestScope.styled() = TerritorySwap(layers, backgroundScope).also { it.styleLoaded() }

    /** Revision 1 is drawn, as source 1, and revision 2 waits, as source 2. */
    private fun TestScope.waiting(): TerritorySwap {
        val swap = styled()
        swap.set(tiles(1u))
        swap.set(tiles(2u))
        verify(layers).show(1, tiles(1u))
        verify(layers).load(2, tiles(2u), under = 1)
        clearInvocations(layers)
        return swap
    }

    private fun TerritorySwap.requested(
        source: Int,
        vararg numbers: Int,
    ) = numbers.forEach { tile(source, TileStep.Requested, tile(it)) }

    private fun TerritorySwap.parsed(
        source: Int,
        number: Int,
    ) {
        tile(source, TileStep.ParseStarted, tile(number))
        tile(source, TileStep.ParseEnded, tile(number))
    }

    @Test
    fun `territory swap draws the first revision at once when a style is loaded`() =
        runTest {
            val swap = styled()

            swap.set(tiles(1u))

            verify(layers).show(1, tiles(1u))
            verifyNoMoreInteractions(layers)
            assertEquals(1, swap.newest)
        }

    @Test
    fun `territory swap draws nothing when no style is loaded`() =
        runTest {
            TerritorySwap(layers, backgroundScope).set(tiles(1u))

            verifyNoInteractions(layers)
        }

    @Test
    fun `territory swap leaves the map alone when the same tiles are set again`() =
        runTest {
            val swap = styled()
            swap.set(tiles(1u))
            clearInvocations(layers)

            swap.set(tiles(1u))

            verifyNoInteractions(layers)
        }

    @Test
    fun `territory swap swaps once when every tile asked for has parsed and a frame ends`() =
        runTest {
            val swap = waiting()
            swap.requested(2, 1, 2)
            swap.frame(fully = false)
            swap.parsed(2, 1)
            // Nothing parses now, but one tile asked for has not.
            swap.frame(fully = false)
            verifyNoInteractions(layers)

            swap.parsed(2, 2)
            verifyNoInteractions(layers)
            swap.frame(fully = false)
            swap.frame(fully = true)
            advanceTimeBy(TerritorySwap.SWAP_WITHIN * 2)

            verify(layers).swap(from = 1, to = 2)
            verifyNoMoreInteractions(layers)
            assertEquals(2, swap.newest)
        }

    @Test
    fun `territory swap swaps on a fully rendered frame when a tile answered empty never parses`() =
        runTest {
            val swap = waiting()
            swap.requested(2, 1, 2)
            swap.parsed(2, 1)
            swap.frame(fully = false)
            verifyNoInteractions(layers)

            swap.frame(fully = true)

            verify(layers).swap(from = 1, to = 2)
        }

    @Test
    fun `territory swap waits when a full frame comes before the source's first tile`() =
        runTest {
            val swap = waiting()

            swap.frame(fully = true)

            verifyNoInteractions(layers)
        }

    @Test
    fun `territory swap swaps once the rest have parsed when a tile's read has failed`() =
        runTest {
            val swap = waiting()
            swap.requested(2, 1, 2)
            // The map does not ask for it again.
            swap.tile(2, TileStep.Failed, tile(1))
            swap.frame(fully = false)
            verifyNoInteractions(layers)

            swap.parsed(2, 2)
            swap.frame(fully = false)

            verify(layers).swap(from = 1, to = 2)
        }

    @Test
    fun `territory swap waits for no tile that left the view`() =
        runTest {
            val swap = waiting()
            swap.requested(2, 1, 2)
            swap.parsed(2, 1)
            swap.tile(2, TileStep.Canceled, tile(2))

            swap.frame(fully = false)

            verify(layers).swap(from = 1, to = 2)
        }

    @Test
    fun `territory swap swaps anyway when nothing says the tiles are ready`() =
        runTest {
            waiting()
            advanceTimeBy(TerritorySwap.SWAP_WITHIN - 1.milliseconds)
            runCurrent()
            verifyNoInteractions(layers)

            advanceTimeBy(1.milliseconds)
            runCurrent()

            verify(layers).swap(from = 1, to = 2)
        }

    @Test
    fun `territory swap drops the waiting revision when a newer one arrives`() =
        runTest {
            val swap = waiting()
            advanceTimeBy(1_500.milliseconds)

            swap.set(tiles(3u))

            val order = inOrder(layers)
            order.verify(layers).remove(2)
            order.verify(layers).load(3, tiles(3u), under = 1)
            assertEquals(3, swap.newest)
            // The dropped one's time is up; the newest's is not.
            advanceTimeBy(1_000.milliseconds)
            runCurrent()
            verify(layers, never()).swap(any(), any())
            advanceTimeBy(1_000.milliseconds)
            runCurrent()
            verify(layers).swap(from = 1, to = 3)
        }

    @Test
    fun `territory swap ignores a late tile when its source was dropped`() =
        runTest {
            val swap = waiting()
            swap.requested(2, 1)
            swap.set(tiles(3u))
            clearInvocations(layers)

            swap.parsed(2, 1)
            swap.frame(fully = true)

            verifyNoInteractions(layers)
        }

    @Test
    fun `territory swap removes both sources when the overlay goes off while one waits`() =
        runTest {
            val swap = waiting()

            swap.set(null)
            advanceTimeBy(TerritorySwap.SWAP_WITHIN * 2)
            swap.frame(fully = true)

            verify(layers).remove(2)
            verify(layers).remove(1)
            verifyNoMoreInteractions(layers)
            assertNull(swap.newest)
        }

    @Test
    fun `territory swap draws a new source when the overlay comes back`() =
        runTest {
            val swap = styled()
            swap.set(tiles(1u))
            swap.set(null)

            swap.set(tiles(1u))

            verify(layers).show(2, tiles(1u))
        }

    @Test
    fun `territory swap draws the latest revision alone when a style loads while one waits`() =
        runTest {
            val swap = waiting()

            swap.styleGone()
            swap.set(tiles(3u))
            advanceTimeBy(TerritorySwap.SWAP_WITHIN * 2)
            // The old style took its sources with it.
            verifyNoInteractions(layers)
            swap.styleLoaded()

            verify(layers).show(3, tiles(3u))
            verifyNoMoreInteractions(layers)
        }
}
