package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.trailDelta
import racing.deadbear.wartui.appcore.trailSegment

@ExtendWith(MockitoExtension::class)
class TrailFollowerTest {
    @Mock private lateinit var core: AppCore

    @Test
    fun `trail follower asks with epoch and last seq when a delta arrived`() =
        runTest {
            val first =
                trailDelta(
                    epoch = 2u,
                    rev = 4UL,
                    closed = listOf(trailSegment(1u, 10.0 to 20.0, 10.001 to 20.0), trailSegment(2u, 10.001 to 20.0, 10.002 to 20.0)),
                )
            whenever { core.nextTrail(0u, 0u, 0UL) }.thenReturn(first)

            TrailFollower(core).run()

            // The core answered nothing more, so the follower ended there.
            verifyBlocking(core) { nextTrail(2u, 2u, 4UL) }
        }

    @Test
    fun `trail follower replaces segments when delta resets`() =
        runTest {
            whenever { core.nextTrail(0u, 0u, 0UL) }
                .thenReturn(trailDelta(epoch = 1u, rev = 3UL, closed = listOf(trailSegment(1u, 10.0 to 20.0, 10.001 to 20.0))))
            val fresh = trailSegment(1u, 10.1 to 20.1, 10.101 to 20.1)
            whenever { core.nextTrail(1u, 1u, 3UL) }.thenReturn(trailDelta(epoch = 2u, rev = 1UL, reset = true, closed = listOf(fresh)))
            val follower = TrailFollower(core)

            follower.run()

            val trail = follower.trail.value
            assertEquals(2u, trail?.epoch)
            assertEquals(listOf(LatLon(10.1, 20.1), LatLon(10.101, 20.1)), trail?.closed?.single()?.points)
        }

    @Test
    fun `trail follower appends segments when delta continues`() =
        runTest {
            whenever { core.nextTrail(0u, 0u, 0UL) }
                .thenReturn(trailDelta(epoch = 1u, rev = 3UL, closed = listOf(trailSegment(1u, 10.0 to 20.0, 10.001 to 20.0))))
            whenever { core.nextTrail(1u, 1u, 3UL) }
                .thenReturn(
                    trailDelta(epoch = 1u, rev = 5UL, reset = false, closed = listOf(trailSegment(2u, 10.001 to 20.0, 10.002 to 20.0))),
                )
            val follower = TrailFollower(core)

            follower.run()

            assertEquals(
                listOf(1u, 2u),
                follower.trail.value
                    ?.closed
                    ?.map { it.seq },
            )
        }

    @Test
    fun `trail follower passes the rev it was given when it asks again`() =
        runTest {
            // Only the open segment moved: no closed seq to pass on, so the rev says what was seen.
            whenever { core.nextTrail(0u, 0u, 0UL) }
                .thenReturn(trailDelta(epoch = 1u, rev = 9UL, open = trailSegment(1u, 10.0 to 20.0, 10.001 to 20.0)))

            TrailFollower(core).run()

            verifyBlocking(core) { nextTrail(1u, 0u, 9UL) }
        }
}
