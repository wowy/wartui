package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.mock
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.StreetsEnd
import racing.deadbear.wartui.core.StreetsFault
import racing.deadbear.wartui.core.StreetsHeld
import racing.deadbear.wartui.core.StreetsOrder

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class KeptStreetsTest {
    @Mock private lateinit var regions: OfflineRegions

    @Mock private lateinit var old: KeptRegion

    @Mock private lateinit var region: KeptRegion

    @Mock private lateinit var stale: KeptRegion

    @Mock private lateinit var other: KeptRegion

    @Mock private lateinit var log: AppLog

    private val orders = MutableStateFlow<StreetsOrder?>(null)
    private val reports = mutableListOf<MapIntent>()
    private val events = Channel<RegionEvent>(Channel.UNLIMITED)

    /** A synthetic box near 0° N 0° E, its center and radius, and OpenFreeMap's limits. It adds an area. */
    private val order =
        StreetsOrder(
            id = 7u,
            lat = 0.2,
            lon = 0.3,
            meters = 80_000.0,
            keptUnix = 1_700_000_000,
            replaces = null,
            south = 0.1,
            west = 0.2,
            north = 0.3,
            east = 0.4,
            minZoom = 0u,
            topZoom = 13u,
            tiles = 2_475u,
            maxBytes = 50_000_000u,
            parallel = 4u,
        )
    private val area = KeepArea(south = 0.1, west = 0.2, north = 0.3, east = 0.4, minZoom = 0, maxZoom = 13)
    private val plan = KeptPlan(tiles = 2_475u, top = 13u, lat = 0.2, lon = 0.3, meters = 80_000.0, kept = 1_700_000_000)

    /** [plan] once its keep ended kept or capped. */
    private val donePlan = plan.copy(done = true)

    /** [order], replacing [old]'s region. */
    private val replacing = order.copy(replaces = 1u)

    /** What [old] was kept as: another synthetic center, days before [order]. */
    private val oldPlan =
        KeptPlan(tiles = 2_310u, top = 11u, lat = 1.2, lon = 1.3, meters = 160_000.0, kept = 1_699_000_000, done = true)

    /** What [other] was kept as. */
    private val otherPlan =
        KeptPlan(tiles = 900u, top = 12u, lat = 2.2, lon = 2.3, meters = 40_000.0, kept = 1_698_000_000, done = true)

    /** What the core hears of region [id], planned as [plan], holding [tiles] and [bytes]. */
    private fun held(
        id: ULong,
        plan: KeptPlan,
        tiles: UInt,
        bytes: ULong,
    ) = StreetsHeld(id, tiles, plan.tiles, plan.top, bytes, plan.lat, plan.lon, plan.meters, plan.kept)

    /** [old] as the core hears of it once [oldHolds] holds 1,200 tiles and 18.3 MB. */
    private val oldHeld = held(1u, oldPlan, 1_200u, 18_300_000u)

    /** The bytes at which a download of [order] stops: four requests of 512 KiB short of its cap. */
    private val stopAt = 50_000_000L - 4 * 512 * 1024

    private val saved = 100L * 1024 * 1024

    private fun status(
        tiles: Long,
        bytes: Long,
        complete: Boolean = false,
    ) = RegionStatus(tiles, bytes, complete)

    /** The keeper, following [orders] on [TestScope.backgroundScope]. */
    private fun TestScope.keeper(): KeptStreets {
        val keeper = KeptStreets(regions, log)
        backgroundScope.launch { keeper.follow(orders) { reports += it } }
        runCurrent()
        return keeper
    }

    /** The keep finds no region and makes [region], which reports through [events]. */
    private suspend fun newRegion() {
        whenever { regions.regions() }.thenReturn(emptyList(), listOf(region))
        whenever { regions.create(area, plan) }.thenReturn(region)
        whenever(region.id).thenReturn(2)
        whenever(region.download()).thenReturn(events.receiveAsFlow())
    }

    /** [old] is kept as a keep starts, holding [held]. */
    private suspend fun oldHolds(held: RegionStatus) {
        whenever(old.id).thenReturn(1)
        whenever(old.plan).thenReturn(oldPlan)
        whenever { old.status() }.thenReturn(held)
    }

    /** [other] is kept too, as region 3, holding 900 tiles and 10 MB. */
    private suspend fun otherHolds() {
        whenever(other.id).thenReturn(3)
        whenever(other.plan).thenReturn(otherPlan)
        whenever { other.status() }.thenReturn(status(900, 10_000_000))
    }

    /** [other] as the core hears of it once [otherHolds]. */
    private val otherHeld get() = held(3u, otherPlan, 900u, 10_000_000u)

    /** [region] holds [held] once the keep ends, when the keeper measures it. */
    private suspend fun regionHolds(held: RegionStatus) {
        whenever { regions.exists() }.thenReturn(true)
        whenever(region.plan).thenReturn(donePlan)
        whenever { region.status() }.thenReturn(held)
    }

    /** [region]'s keep ends kept or capped holding [held], and it is marked done. */
    private suspend fun regionKept(held: RegionStatus) {
        regionHolds(held)
        whenever { region.markDone() }.thenReturn(true)
    }

    private fun ended() = reports.filterIsInstance<MapIntent.StreetsEnded>()

    /** The areas the core last heard of. */
    private fun lastHeld() = reports.filterIsInstance<MapIntent.StreetsHeld>().last()

    @Test
    fun `kept streets read nothing and set nothing up at start`() =
        runTest {
            keeper()

            assertEquals(emptyList<MapIntent>(), reports)
            verifyNoInteractions(regions)
        }

    @Test
    fun `kept streets tell the core nothing is held when refreshed with no map run`() =
        runTest {
            whenever { regions.exists() }.thenReturn(false)
            val keeper = keeper()

            keeper.refreshHeld()

            assertEquals(listOf(MapIntent.StreetsHeld(emptyList())), reports)
            verifyBlocking(regions, never()) { regions() }
        }

    @Test
    fun `kept streets tell the core what the region holds and what it was kept as when refreshed`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old))
            oldHolds(status(1_200, 18_300_000))
            val keeper = keeper()

            keeper.refreshHeld()

            assertEquals(listOf(MapIntent.StreetsHeld(listOf(oldHeld))), reports)
        }

    @Test
    fun `kept streets make the new region beside the old one when a new order comes`() =
        runTest {
            whenever { regions.regions() }.thenReturn(listOf(old))
            whenever { regions.create(area, plan) }.thenReturn(region)
            whenever(region.download()).thenReturn(events.receiveAsFlow())
            // The keep still runs as the test ends, and measures nothing then.
            whenever { regions.exists() }.thenReturn(false)
            keeper()

            orders.value = order
            runCurrent()

            inOrder(regions, region) {
                verifyBlocking(regions) { create(area, plan) }
                verify(region).download()
            }
            verifyBlocking(old, never()) { delete() }
        }

    @Test
    fun `kept plan holds the tiles the top zoom the center the radius the time and whether its keep finished`() {
        assertEquals(
            """{"tiles":2475,"top":13,"lat":0.2,"lon":0.3,"meters":80000.0,"kept":1700000000,"done":false}""",
            plan.encode().toString(Charsets.UTF_8),
        )
        assertEquals(plan, KeptPlan.decode(plan.encode()))
        assertEquals(donePlan, KeptPlan.decode(donePlan.encode()))
        // Metadata without the flag reads as not done.
        val unflagged = """{"tiles":2475,"top":13,"lat":0.2,"lon":0.3,"meters":80000.0,"kept":1700000000}"""
        assertEquals(plan, KeptPlan.decode(unflagged.toByteArray()))
        assertNull(KeptPlan.decode("{}".toByteArray()))
    }

    @Test
    fun `kept plan reads back a center west and south of zero and one Kotlin writes with an exponent`() {
        val small = KeptPlan(tiles = 5u, top = 4u, lat = -0.00001, lon = -1.5e-7, meters = 1_000.5, kept = -1, done = true)

        assertEquals(small, KeptPlan.decode(small.encode()))
    }

    @Test
    fun `kept plan reads as none when its metadata holds no center radius or time`() {
        // What a region kept before areas had centers holds.
        assertNull(KeptPlan.decode("""{"tiles":2475,"top":13,"done":true}""".toByteArray()))
        assertNull(KeptPlan.decode("""{"tiles":2475,"top":13,"lat":0.2,"lon":0.3,"kept":1700000000,"done":true}""".toByteArray()))
        assertNull(KeptPlan.decode("""{"tiles":2475,"top":13,"lat":0.2,"lon":0.3,"meters":80000.0,"done":true}""".toByteArray()))
    }

    @Test
    fun `kept plan prints no center`() {
        assertEquals("KeptPlan(tiles=2475, top=13, meters=80000.0, kept=1700000000, done=false)", plan.toString())
    }

    @Test
    fun `kept streets report progress at most twice a second`() =
        runTest {
            newRegion()
            // The keep still runs as the test ends, and measures nothing then.
            whenever { regions.exists() }.thenReturn(false)
            keeper()
            orders.value = order
            runCurrent()

            for (tiles in 1L..20L) {
                events.send(RegionEvent.Status(status(tiles, tiles * 1_000)))
                advanceTimeBy(100)
            }
            runCurrent()

            // Two seconds of a status every tenth of one.
            assertEquals(4, reports.filterIsInstance<MapIntent.StreetsProgress>().size)
        }

    @Test
    fun `kept streets report what is held then the last progress then kept when the region completes`() =
        runTest {
            newRegion()
            regionKept(status(2_475, 31_200_000, complete = true))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            assertEquals(
                listOf(
                    MapIntent.StreetsHeld(listOf(held(2u, donePlan, 2_475u, 31_200_000u))),
                    MapIntent.StreetsProgress(7u, 2_475u, 31_200_000u),
                    MapIntent.StreetsEnded(7u, StreetsEnd.Kept),
                ),
                reports,
            )
        }

    @Test
    fun `kept streets tell the core the new area without the one it replaces before the keep ends`() =
        runTest {
            newRegion()
            whenever(old.id).thenReturn(1)
            whenever { old.status() }.thenReturn(status(1_200, 18_300_000))
            otherHolds()
            regionKept(status(2_475, 31_200_000, complete = true))
            whenever { regions.regions() }.thenReturn(listOf(old, other), listOf(other, region))
            whenever { old.delete() }.thenReturn(true)
            keeper()
            orders.value = replacing
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            // A REFRESH the end makes way for is placed against these, not the areas as the keep started.
            val told = reports.indexOf(MapIntent.StreetsHeld(listOf(held(2u, donePlan, 2_475u, 31_200_000u), otherHeld)))
            val kept = reports.indexOf(MapIntent.StreetsEnded(7u, StreetsEnd.Kept))
            assertTrue(told in 0..<kept, "held before the end, not $reports")
            assertEquals(listOf(told), reports.indices.filter { reports[it] is MapIntent.StreetsHeld })
        }

    @Test
    fun `kept streets stop and report capped when the bytes reach the cap less the requests in flight`() =
        runTest {
            newRegion()
            regionKept(status(1_900, stopAt + 1_000))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(1_800, stopAt - 1)))
            runCurrent()
            assertEquals(emptyList<MapIntent.StreetsEnded>(), ended())

            events.send(RegionEvent.Status(status(1_850, stopAt)))
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Capped)), ended())
            // The core words the capped line from the last count, so it comes first.
            val capped = reports.indexOf(MapIntent.StreetsEnded(7u, StreetsEnd.Capped))
            assertEquals(MapIntent.StreetsProgress(7u, 1_850u, stopAt.toULong()), reports[capped - 1])
            inOrder(region) {
                verify(region).download()
                verifyBlocking(region) { setActive(false) }
            }
        }

    @ParameterizedTest
    @CsvSource("NotFound, NETWORK", "Server, NETWORK", "Connection, NETWORK", "Other, NETWORK")
    fun `kept streets fail with the fault of the error when 30 s pass with no progress`(
        reason: RegionErrorReason,
        fault: StreetsFault,
    ) = runTest {
        newRegion()
        regionHolds(status(10, 20_000))
        keeper()
        orders.value = order
        runCurrent()
        events.send(RegionEvent.Status(status(10, 20_000)))
        runCurrent()

        events.send(RegionEvent.Error(reason))
        advanceTimeBy(29_999)
        assertEquals(emptyList<MapIntent.StreetsEnded>(), ended())
        advanceTimeBy(2)

        assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(fault))), ended())
        verifyBlocking(region) { setActive(false) }
    }

    @Test
    fun `kept streets go on after an error when progress follows`() =
        runTest {
            newRegion()
            regionKept(status(2_475, 31_200_000, complete = true))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Error(RegionErrorReason.Connection))
            advanceTimeBy(20_000)
            events.send(RegionEvent.Status(status(11, 21_000)))
            advanceTimeBy(20_000)
            assertEquals(emptyList<MapIntent.StreetsEnded>(), ended())
            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Kept)), ended())
        }

    @Test
    fun `kept streets fail as the network when no status comes for 30 s`() =
        runTest {
            newRegion()
            regionHolds(status(0, 0))
            keeper()
            orders.value = order
            runCurrent()

            advanceTimeBy(29_999)
            assertEquals(emptyList<MapIntent.StreetsEnded>(), ended())
            advanceTimeBy(2)

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.NETWORK))), ended())
        }

    @Test
    fun `kept streets fail as the network when the download stops for 30 s with no error`() =
        runTest {
            newRegion()
            regionHolds(status(10, 20_000))
            keeper()
            orders.value = order
            runCurrent()
            advanceTimeBy(20_000)
            events.send(RegionEvent.Status(status(10, 20_000)))
            runCurrent()

            // The watch starts again at the last progress.
            advanceTimeBy(29_999)
            assertEquals(emptyList<MapIntent.StreetsEnded>(), ended())
            advanceTimeBy(2)

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.NETWORK))), ended())
        }

    @Test
    fun `kept streets fail when statuses come but show no progress`() =
        runTest {
            newRegion()
            regionHolds(status(10, 20_000))
            keeper()
            orders.value = order
            runCurrent()
            events.send(RegionEvent.Status(status(10, 20_000)))
            runCurrent()

            events.send(RegionEvent.Error(RegionErrorReason.Connection))
            advanceTimeBy(10_000)
            // A status with nothing new, and a later failure of another kind.
            events.send(RegionEvent.Status(status(10, 20_000)))
            events.send(RegionEvent.Error(RegionErrorReason.Other))
            advanceTimeBy(20_001)

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.NETWORK))), ended())
        }

    @Test
    fun `kept streets show the old region as held and go on when read during a keep`() =
        runTest {
            newRegion()
            oldHolds(status(1_200, 18_300_000))
            regionKept(status(2_475, 31_200_000, complete = true))
            // Kept as the keep starts, both during it, and the new one once the old is deleted.
            whenever { regions.regions() }.thenReturn(listOf(old), listOf(old, region), listOf(region))
            val keeper = keeper()
            orders.value = order
            runCurrent()
            events.send(RegionEvent.Status(status(600, 9_400_000)))
            runCurrent()

            keeper.refreshHeld()
            assertEquals(MapIntent.StreetsHeld(listOf(oldHeld)), reports.last())
            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Kept)), ended())
            // Only the keep follows the region's download, and reading it mid-keep reads only the old one.
            verify(region).download()
            verifyBlocking(region) { status() }
        }

    @Test
    fun `kept streets log a failed request once by its reason alone`() =
        runTest {
            newRegion()
            // The keep still runs as the test ends, and measures nothing then.
            whenever { regions.exists() }.thenReturn(false)
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Error(RegionErrorReason.Server))
            events.send(RegionEvent.Error(RegionErrorReason.Server))
            runCurrent()

            verify(log).warn("streets keep: a request failed (Server); MapLibre tries it again")
        }

    @Test
    fun `kept streets report a network failure when the tile count limit stops the download`() =
        runTest {
            newRegion()
            regionHolds(status(10, 20_000))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.TileLimit)
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.NETWORK))), ended())
        }

    @Test
    fun `kept streets report a storage failure and limit no requests when no region can be made`() =
        runTest {
            whenever { regions.exists() }.thenReturn(false)
            whenever { regions.regions() }.thenReturn(emptyList())
            whenever { regions.create(area, plan) }.thenReturn(null)
            keeper()

            orders.value = order
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.STORAGE))), ended())
            verify(regions, never()).limitRequests(any())
        }

    @Test
    fun `kept streets make no region and report a storage failure when the regions cannot be listed`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(null)
            keeper()

            orders.value = order
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.STORAGE))), ended())
            verifyBlocking(regions, never()) { create(any(), any()) }
            verify(regions, never()).limitRequests(any())
        }

    @Test
    fun `kept streets limit requests to the order parallel and restore them when the keep ends`() =
        runTest {
            newRegion()
            regionKept(status(2_475, 31_200_000, complete = true))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            inOrder(regions, region) {
                verify(regions).limitRequests(4)
                verifyBlocking(region) { setActive(false) }
                verifyBlocking(regions) { restoreRequests() }
            }
        }

    @Test
    fun `kept streets stop the download before restoring the request limit when capped`() =
        runTest {
            newRegion()
            regionKept(status(1_900, stopAt + 1_000))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(1_850, stopAt + 1)))
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Capped)), ended())
            // MapLibre's queued requests are canceled, not sent at once under a raised limit.
            inOrder(regions, region) {
                verify(regions).limitRequests(4)
                verifyBlocking(region) { setActive(false) }
                verifyBlocking(regions) { restoreRequests() }
            }
        }

    @Test
    fun `kept streets restore the request limit when stopping the download fails`() =
        runTest {
            newRegion()
            whenever { region.setActive(false) }.thenThrow(IllegalStateException("not stopped"))
            // The throw ends the keep and its follower, so they run beside the test, which keeps it.
            val thrown = mutableListOf<Throwable>()
            val beside =
                CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler) + CoroutineExceptionHandler { _, e -> thrown += e })
            val keeper = KeptStreets(regions, log)
            beside.launch { keeper.follow(orders) { reports += it } }
            runCurrent()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            verifyBlocking(regions) { restoreRequests() }
            assertTrue(thrown.single() is IllegalStateException, "the stop's failure, not $thrown")
            beside.cancel()
        }

    @Test
    fun `kept streets restore requests when the keep fails`() =
        runTest {
            newRegion()
            regionHolds(status(10, 20_000))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Error(RegionErrorReason.Connection))
            advanceTimeBy(30_001)

            inOrder(regions, region) {
                verify(regions).limitRequests(4)
                verifyBlocking(region) { setActive(false) }
                verifyBlocking(regions) { restoreRequests() }
            }
        }

    @Test
    fun `kept streets delete the new region keep every area and report no end when the order leaves`() =
        runTest {
            newRegion()
            oldHolds(status(1_200, 18_300_000))
            otherHolds()
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old, other))
            whenever { region.delete() }.thenReturn(true)
            keeper()
            // Even the area the order names stays: only a good end drops it.
            orders.value = replacing
            runCurrent()
            events.send(RegionEvent.Status(status(600, 9_400_000)))
            runCurrent()

            orders.value = null
            runCurrent()

            assertEquals(emptyList<MapIntent.StreetsEnded>(), ended())
            assertEquals(MapIntent.StreetsHeld(listOf(oldHeld, otherHeld)), reports.last())
            inOrder(region) {
                verifyBlocking(region) { setActive(false) }
                verifyBlocking(region) { delete() }
            }
            verifyBlocking(old, never()) { delete() }
            verifyBlocking(other, never()) { delete() }
            inOrder(regions, region) {
                verify(regions).limitRequests(4)
                verifyBlocking(region) { setActive(false) }
                verifyBlocking(regions) { restoreRequests() }
            }
        }

    @Test
    fun `kept streets stop the download before deleting when cleared during a keep`() =
        runTest {
            newRegion()
            whenever { regions.exists() }.thenReturn(true)
            // The keep's end deletes the region it made, so nothing is listed after it.
            whenever { regions.regions() }.thenReturn(emptyList())
            whenever { region.delete() }.thenReturn(true)
            whenever { regions.clearAmbient() }.thenReturn(true)
            val keeper = keeper()
            orders.value = order
            runCurrent()

            keeper.clear()
            runCurrent()

            inOrder(regions, region) {
                verify(region).download()
                verifyBlocking(region) { setActive(false) }
                verifyBlocking(regions) { restoreRequests() }
                verifyBlocking(region) { delete() }
                verifyBlocking(regions) { clearAmbient() }
            }
            assertEquals(MapIntent.StreetsHeld(emptyList()), reports.last())
        }

    @Test
    fun `kept streets clear the saved streets and measure what is left when the regions cannot be listed`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(null)
            whenever { regions.clearAmbient() }.thenReturn(true)
            val keeper = keeper()

            keeper.clear()

            verifyBlocking(regions) { clearAmbient() }
            // Listed once to drop and once to measure.
            verifyBlocking(regions, times(2)) { regions() }
            // Unlisted, nothing is known to be held, and the core keeps what it had.
            assertEquals(emptyList<MapIntent>(), reports)
        }

    @Test
    fun `kept streets clear nothing and set nothing up when no map has run`() =
        runTest {
            whenever { regions.exists() }.thenReturn(false)
            val keeper = keeper()

            keeper.clear()

            verifyBlocking(regions, never()) { clearAmbient() }
            verifyBlocking(regions, never()) { regions() }
            assertEquals(listOf(MapIntent.StreetsHeld(emptyList())), reports)
        }

    @Test
    fun `kept streets cap the ambient cache at the saved streets and the kept ones together`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            // Measured, listed to drop, then gone.
            whenever { regions.regions() }.thenReturn(listOf(old), listOf(old), emptyList())
            whenever(old.plan).thenReturn(donePlan)
            whenever { old.status() }.thenReturn(status(2_475, 31_200_000, complete = true))
            whenever { old.delete() }.thenReturn(true)
            whenever { regions.clearAmbient() }.thenReturn(true)
            val keeper = KeptStreets(regions, log)

            // Before the kept streets are measured, room for a whole keep.
            keeper.configure(saved, errorsLogged = true)
            backgroundScope.launch { keeper.follow(orders) { reports += it } }
            runCurrent()
            keeper.refreshHeld()
            keeper.clear()

            inOrder(regions) {
                verifyBlocking(regions) { configure(saved + 50_000_000, true) }
                verifyBlocking(regions) { configure(saved + 31_200_000, true) }
                verifyBlocking(regions) { configure(saved, true) }
            }
        }

    @Test
    fun `kept streets leave the order cap as room while a keep runs`() =
        runTest {
            newRegion()
            whenever { regions.exists() }.thenReturn(false)
            val keeper = KeptStreets(regions, log)
            keeper.configure(saved, errorsLogged = false)
            backgroundScope.launch { keeper.follow(orders) { reports += it } }
            runCurrent()
            keeper.refreshHeld()

            orders.value = order
            runCurrent()

            // Read while it runs, the cap still leaves the keep's whole room.
            keeper.refreshHeld()

            verifyBlocking(regions) { configure(saved, false) }
            inOrder(regions) {
                // Nothing kept yet, then a whole keep's room as one starts.
                verifyBlocking(regions) { configure(saved, false) }
                verifyBlocking(regions) { configure(saved + 50_000_000, false) }
                verifyBlocking(regions) { create(area, plan) }
            }
        }

    @Test
    fun `kept streets cap by the sum of every area and tell the core each one when several are held`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(region, other, old))
            oldHolds(status(1_200, 18_300_000))
            otherHolds()
            whenever(region.id).thenReturn(5)
            whenever(region.plan).thenReturn(donePlan)
            whenever { region.status() }.thenReturn(status(2_475, 31_200_000))
            val keeper = KeptStreets(regions, log)
            keeper.configure(saved, errorsLogged = false)
            backgroundScope.launch { keeper.follow(orders) { reports += it } }
            runCurrent()

            keeper.refreshHeld()

            verifyBlocking(regions) { configure(saved + 18_300_000 + 10_000_000 + 31_200_000, false) }
            // Oldest made first; the core orders the rows itself.
            val newest = held(5u, donePlan, 2_475u, 31_200_000u)
            assertEquals(listOf(MapIntent.StreetsHeld(listOf(oldHeld, otherHeld, newest))), reports)
        }

    @Test
    fun `kept streets count a region they cannot read as a whole keep`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old))
            whenever(old.plan).thenReturn(donePlan)
            whenever { old.status() }.thenReturn(null)
            val keeper = KeptStreets(regions, log)
            keeper.configure(saved, errorsLogged = false)

            keeper.refreshHeld()

            verifyBlocking(regions, times(2)) { configure(saved + 50_000_000, false) }
        }

    @Test
    fun `kept streets tell the core a done area with no tiles or bytes when its status cannot be read`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            val five =
                (1L..5L).map { id ->
                    mock<KeptRegion>().also { area ->
                        whenever(area.id).thenReturn(id)
                        whenever(area.plan).thenReturn(donePlan)
                        whenever { area.status() }.thenReturn(if (id == 3L) null else status(2_475, 31_200_000))
                    }
                }
            whenever { regions.regions() }.thenReturn(five)
            val keeper = keeper()

            keeper.refreshHeld()

            // The core counts all five, so it never plans a sixth.
            val told = (1uL..5uL).map { id -> if (id == 3uL) held(id, donePlan, 0u, 0u) else held(id, donePlan, 2_475u, 31_200_000u) }
            assertEquals(listOf(MapIntent.StreetsHeld(told)), reports)
        }

    @Test
    fun `kept streets change nothing when the regions cannot be listed as they measure`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(null)
            val keeper = KeptStreets(regions, log)
            keeper.configure(saved, errorsLogged = false)
            backgroundScope.launch { keeper.follow(orders) { reports += it } }
            runCurrent()

            keeper.refreshHeld()

            // Only the configure that gave the saved streets' cap.
            verifyBlocking(regions) { configure(saved + 50_000_000, false) }
            assertEquals(emptyList<MapIntent>(), reports)
        }

    @ParameterizedTest
    @CsvSource("true, 31200000, Kept", "false, 48000000, Capped")
    fun `kept streets delete only the region the order replaces once the new one ends kept or capped`(
        complete: Boolean,
        bytes: Long,
        kind: String,
    ) = runTest {
        newRegion()
        whenever(old.id).thenReturn(1)
        whenever { old.status() }.thenReturn(status(1_200, 18_300_000))
        otherHolds()
        regionKept(status(2_475, bytes, complete))
        whenever { regions.regions() }.thenReturn(listOf(old, other), listOf(other, region))
        whenever { old.delete() }.thenReturn(true)
        keeper()
        orders.value = replacing
        runCurrent()

        events.send(RegionEvent.Status(status(2_475, bytes, complete)))
        runCurrent()

        assertEquals(kind, ended().single().end::class.simpleName)
        assertEquals(MapIntent.StreetsHeld(listOf(held(2u, donePlan, 2_475u, bytes.toULong()), otherHeld)), lastHeld())
        inOrder(region, old) {
            verifyBlocking(region) { markDone() }
            verifyBlocking(old) { setActive(false) }
            verifyBlocking(old) { delete() }
        }
        verifyBlocking(region, never()) { delete() }
        verifyBlocking(other, never()) { setActive(false) }
        verifyBlocking(other, never()) { delete() }
    }

    @Test
    fun `kept streets drop no region when a keep that adds an area ends kept`() =
        runTest {
            newRegion()
            oldHolds(status(1_200, 18_300_000))
            otherHolds()
            regionKept(status(2_475, 31_200_000, complete = true))
            whenever { regions.regions() }.thenReturn(listOf(old, other), listOf(old, region, other))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Kept)), ended())
            val added = held(2u, donePlan, 2_475u, 31_200_000u)
            assertEquals(MapIntent.StreetsHeld(listOf(oldHeld, added, otherHeld)), lastHeld())
            verifyBlocking(old, never()) { delete() }
            verifyBlocking(other, never()) { delete() }
        }

    @Test
    fun `kept streets drop no region when the region the order replaces was not listed as the keep started`() =
        runTest {
            newRegion()
            otherHolds()
            regionKept(status(2_475, 31_200_000, complete = true))
            // Region 1 is gone by the time the keep starts; only [other] is there.
            whenever { regions.regions() }.thenReturn(listOf(other), listOf(other, region))
            keeper()
            orders.value = replacing
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Kept)), ended())
            verifyBlocking(other, never()) { delete() }
        }

    @Test
    fun `kept streets delete the new region and keep every area when the keep fails`() =
        runTest {
            newRegion()
            oldHolds(status(1_200, 18_300_000))
            otherHolds()
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old, other))
            whenever { region.delete() }.thenReturn(true)
            keeper()
            // Even the area the order names stays: only a good end drops it.
            orders.value = replacing
            runCurrent()

            events.send(RegionEvent.TileLimit)
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.NETWORK))), ended())
            assertEquals(MapIntent.StreetsHeld(listOf(oldHeld, otherHeld)), lastHeld())
            verifyBlocking(region) { delete() }
            verifyBlocking(old, never()) { delete() }
            verifyBlocking(other, never()) { delete() }
        }

    @Test
    fun `kept streets cap the ambient cache at the saved the old and the order bytes while a keep runs`() =
        runTest {
            newRegion()
            whenever { old.status() }.thenReturn(status(1_200, 18_300_000))
            whenever { regions.regions() }.thenReturn(listOf(old))
            // The keep still runs as the test ends, and measures nothing then.
            whenever { regions.exists() }.thenReturn(false)
            val keeper = KeptStreets(regions, log)
            keeper.configure(saved, errorsLogged = false)
            backgroundScope.launch { keeper.follow(orders) { reports += it } }
            runCurrent()

            orders.value = order
            runCurrent()

            inOrder(regions) {
                verifyBlocking(regions) { configure(saved + 18_300_000 + 50_000_000, false) }
                verifyBlocking(regions) { create(area, plan) }
            }
        }

    @Test
    fun `kept streets delete an unfinished region and hold the done one when they measure`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            // A keep that never ended left the newer region, unmarked.
            whenever { regions.regions() }.thenReturn(listOf(old, stale))
            oldHolds(status(1_200, 18_300_000))
            whenever(stale.id).thenReturn(3)
            whenever(stale.plan).thenReturn(plan)
            whenever { stale.delete() }.thenReturn(true)
            val keeper = KeptStreets(regions, log)
            keeper.configure(saved, errorsLogged = false)
            backgroundScope.launch { keeper.follow(orders) { reports += it } }
            runCurrent()

            keeper.refreshHeld()

            assertEquals(listOf(MapIntent.StreetsHeld(listOf(oldHeld))), reports)
            verifyBlocking(regions) { configure(saved + 18_300_000, false) }
            inOrder(stale) {
                verifyBlocking(stale) { setActive(false) }
                verifyBlocking(stale) { delete() }
            }
            verifyBlocking(old, never()) { delete() }
        }

    @Test
    fun `kept streets leave the unfinished region a keep downloads when they measure`() =
        runTest {
            newRegion()
            oldHolds(status(1_200, 18_300_000))
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old), listOf(old, region))
            val keeper = keeper()
            orders.value = order
            runCurrent()

            keeper.refreshHeld()

            assertEquals(MapIntent.StreetsHeld(listOf(oldHeld)), reports.last())
            verifyBlocking(region, never()) { delete() }
            verifyBlocking(old, never()) { delete() }
            // The keep's own end measures nothing as the test ends.
            whenever { regions.exists() }.thenReturn(false)
        }

    @Test
    fun `kept streets fail for storage and keep the area it replaces when the region cannot be marked done`() =
        runTest {
            newRegion()
            oldHolds(status(1_200, 18_300_000))
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old))
            whenever { region.markDone() }.thenReturn(false)
            whenever { region.delete() }.thenReturn(true)
            keeper()
            orders.value = replacing
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.STORAGE))), ended())
            assertEquals(MapIntent.StreetsHeld(listOf(oldHeld)), lastHeld())
            verifyBlocking(region) { delete() }
            verifyBlocking(old, never()) { delete() }
        }

    @Test
    fun `kept streets drop a region whose plan holds no center when they measure`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            // Kept before areas had centers: its metadata does not decode.
            whenever { regions.regions() }.thenReturn(listOf(old, stale))
            oldHolds(status(1_200, 18_300_000))
            whenever(stale.id).thenReturn(3)
            whenever(stale.plan).thenReturn(null)
            whenever { stale.delete() }.thenReturn(true)
            val keeper = keeper()

            keeper.refreshHeld()

            assertEquals(listOf(MapIntent.StreetsHeld(listOf(oldHeld))), reports)
            inOrder(stale) {
                verifyBlocking(stale) { setActive(false) }
                verifyBlocking(stale) { delete() }
            }
            verifyBlocking(old, never()) { delete() }
        }

    @Test
    fun `kept streets remove one area and tell the core the rest when asked`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old, other), listOf(other))
            whenever(old.id).thenReturn(1)
            whenever { old.delete() }.thenReturn(true)
            otherHolds()
            val keeper = keeper()

            keeper.remove(1)

            assertEquals(listOf(MapIntent.StreetsHeld(listOf(otherHeld))), reports)
            inOrder(old) {
                verifyBlocking(old) { setActive(false) }
                verifyBlocking(old) { delete() }
            }
            verifyBlocking(other, never()) { delete() }
        }

    @Test
    fun `kept streets remove nothing and tell the core nothing while a keep runs`() =
        runTest {
            newRegion()
            // The keep still runs as the test ends, and measures nothing then.
            whenever { regions.exists() }.thenReturn(false)
            val keeper = keeper()
            orders.value = order
            runCurrent()

            keeper.remove(1)
            runCurrent()

            // Listed once, as the keep started.
            verifyBlocking(regions, times(1)) { regions() }
            verifyBlocking(old, never()) { delete() }
            assertEquals(emptyList<MapIntent.StreetsHeld>(), reports.filterIsInstance<MapIntent.StreetsHeld>())
        }

    @Test
    fun `kept streets remove an area once the keep before it has ended`() =
        runTest {
            newRegion()
            regionKept(status(5, 20_000, complete = true))
            whenever { regions.regions() }.thenReturn(emptyList(), listOf(region), listOf(region), emptyList())
            whenever { region.delete() }.thenReturn(true)
            val keeper = keeper()
            orders.value = order
            runCurrent()
            events.send(RegionEvent.Status(status(5, 20_000, complete = true)))
            runCurrent()

            keeper.remove(2)

            assertEquals(MapIntent.StreetsHeld(emptyList()), reports.last())
            verifyBlocking(region) { delete() }
        }
}
