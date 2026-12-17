package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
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

    @Mock private lateinit var log: AppLog

    private val orders = MutableStateFlow<StreetsOrder?>(null)
    private val reports = mutableListOf<MapIntent>()
    private val events = Channel<RegionEvent>(Channel.UNLIMITED)

    /** A synthetic box near 0° N 0° E, and OpenFreeMap's limits. */
    private val order =
        StreetsOrder(
            id = 7u,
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
    private val plan = KeptPlan(tiles = 2_475u, top = 13u)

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
        whenever(region.events).thenReturn(events.receiveAsFlow())
    }

    /** [region] holds [held] once the keep ends, when the keeper measures it. */
    private suspend fun regionHolds(held: RegionStatus) {
        whenever { regions.exists() }.thenReturn(true)
        whenever(region.plan).thenReturn(plan)
        whenever { region.status() }.thenReturn(held)
    }

    private fun ended() = reports.filterIsInstance<MapIntent.StreetsEnded>()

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

            assertEquals(listOf(MapIntent.StreetsHeld(null)), reports)
            verifyBlocking(regions, never()) { regions() }
        }

    @Test
    fun `kept streets tell the core what the region holds when refreshed`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old))
            whenever(old.plan).thenReturn(plan)
            whenever { old.status() }.thenReturn(status(1_200, 18_300_000))
            val keeper = keeper()

            keeper.refreshHeld()

            assertEquals(listOf(MapIntent.StreetsHeld(StreetsHeld(1_200u, 2_475u, 13u, 18_300_000u))), reports)
        }

    @Test
    fun `kept streets delete the old region and make one with the order box zooms and metadata when a new order comes`() =
        runTest {
            whenever { regions.regions() }.thenReturn(listOf(old))
            whenever { old.delete() }.thenReturn(true)
            whenever { regions.create(area, plan) }.thenReturn(region)
            whenever(region.events).thenReturn(events.receiveAsFlow())
            // The keep still runs as the test ends, and measures nothing then.
            whenever { regions.exists() }.thenReturn(false)
            keeper()

            orders.value = order
            runCurrent()

            inOrder(old, regions, region) {
                verifyBlocking(old) { setActive(false) }
                verifyBlocking(old) { delete() }
                verifyBlocking(regions) { create(area, plan) }
                verifyBlocking(region) { setActive(true) }
            }
        }

    @Test
    fun `kept plan holds only the tiles and the top zoom`() {
        assertEquals("""{"tiles":2475,"top":13}""", plan.encode().toString(Charsets.UTF_8))
        assertEquals(plan, KeptPlan.decode(plan.encode()))
        assertNull(KeptPlan.decode("{}".toByteArray()))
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
    fun `kept streets report kept with the last progress first when the region completes`() =
        runTest {
            newRegion()
            regionHolds(status(2_475, 31_200_000, complete = true))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            assertEquals(
                listOf(
                    MapIntent.StreetsProgress(7u, 2_475u, 31_200_000u),
                    MapIntent.StreetsEnded(7u, StreetsEnd.Kept),
                    MapIntent.StreetsHeld(StreetsHeld(2_475u, 2_475u, 13u, 31_200_000u)),
                ),
                reports,
            )
        }

    @Test
    fun `kept streets stop and report capped when the bytes reach the cap less the requests in flight`() =
        runTest {
            newRegion()
            regionHolds(status(1_900, stopAt + 1_000))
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
                verifyBlocking(region) { setActive(true) }
                verifyBlocking(region) { setActive(false) }
            }
        }

    @ParameterizedTest
    @CsvSource("NotFound, NETWORK", "Server, NETWORK", "Connection, NETWORK", "Other, STORAGE")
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
            regionHolds(status(2_475, 31_200_000, complete = true))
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
    fun `kept streets fail with the last error reason when a status shows no progress`() =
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

            assertEquals(listOf(MapIntent.StreetsEnded(7u, StreetsEnd.Failed(StreetsFault.STORAGE))), ended())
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
    fun `kept streets limit requests to the order parallel and restore them when the keep ends`() =
        runTest {
            newRegion()
            regionHolds(status(2_475, 31_200_000, complete = true))
            keeper()
            orders.value = order
            runCurrent()

            events.send(RegionEvent.Status(status(2_475, 31_200_000, complete = true)))
            runCurrent()

            inOrder(regions) {
                verify(regions).limitRequests(4)
                verify(regions).restoreRequests()
            }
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

            inOrder(regions) {
                verify(regions).limitRequests(4)
                verify(regions).restoreRequests()
            }
        }

    @Test
    fun `kept streets stop the download keep what landed and report no end when the order leaves`() =
        runTest {
            newRegion()
            regionHolds(status(600, 9_400_000))
            keeper()
            orders.value = order
            runCurrent()
            events.send(RegionEvent.Status(status(600, 9_400_000)))
            runCurrent()

            orders.value = null
            runCurrent()

            assertEquals(emptyList<MapIntent.StreetsEnded>(), ended())
            assertEquals(MapIntent.StreetsHeld(StreetsHeld(600u, 2_475u, 13u, 9_400_000u)), reports.last())
            verifyBlocking(region) { setActive(false) }
            verifyBlocking(region, never()) { delete() }
            inOrder(regions) {
                verify(regions).limitRequests(4)
                verify(regions).restoreRequests()
            }
        }

    @Test
    fun `kept streets stop the download before deleting when cleared during a keep`() =
        runTest {
            newRegion()
            regionHolds(status(600, 9_400_000))
            whenever { region.delete() }.thenReturn(true)
            whenever { regions.clearAmbient() }.thenReturn(true)
            val keeper = keeper()
            orders.value = order
            runCurrent()

            keeper.clear()
            runCurrent()

            inOrder(regions, region) {
                verifyBlocking(region) { setActive(true) }
                verify(regions).restoreRequests()
                verifyBlocking(region) { setActive(false) }
                verifyBlocking(region) { delete() }
                verifyBlocking(regions) { clearAmbient() }
            }
            assertEquals(MapIntent.StreetsHeld(null), reports.last())
        }

    @Test
    fun `kept streets clear nothing and set nothing up when no map has run`() =
        runTest {
            whenever { regions.exists() }.thenReturn(false)
            val keeper = keeper()

            keeper.clear()

            verifyBlocking(regions, never()) { clearAmbient() }
            verifyBlocking(regions, never()) { regions() }
            assertEquals(listOf(MapIntent.StreetsHeld(null)), reports)
        }

    @Test
    fun `kept streets cap the ambient cache at the saved streets and the kept ones together`() =
        runTest {
            whenever { regions.exists() }.thenReturn(true)
            whenever { regions.regions() }.thenReturn(listOf(old))
            whenever(old.plan).thenReturn(plan)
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
}
