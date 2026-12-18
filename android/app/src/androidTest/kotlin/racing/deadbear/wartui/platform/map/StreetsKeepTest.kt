package racing.deadbear.wartui.platform.map

import android.util.Log
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.Interceptor
import okhttp3.Response
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.maplibre.android.module.http.HttpRequestUtil
import racing.deadbear.wartui.appcore.LogcatLog
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.StreetsEnd
import racing.deadbear.wartui.core.StreetsHeld
import racing.deadbear.wartui.core.StreetsOrder
import racing.deadbear.wartui.ui.map.MAP_LOG_TAG
import racing.deadbear.wartui.ui.map.MapLibreSetup
import java.io.IOException
import java.util.Collections
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.ln
import kotlin.math.tan
import kotlin.random.Random
import kotlin.time.Duration.Companion.seconds

/**
 * MapLibre's real offline download, run by [KeptStreets] from an order, against a tile host on the
 * device itself. The production style asks `tiles.openfreemap.org`, and an interceptor ahead of
 * the app's own sends each such request to a local [MockWebServer], path and all: no request
 * leaves the device, and one for any other host fails the test.
 *
 * The host serves HTTPS, with a certificate for 127.0.0.1 that only the test's client trusts. Below
 * Android 17 the platform refuses plain HTTP to every host, 127.0.0.1 included, as the app sets no
 * network security config; Android 17 lets it through to loopback, which once hid this.
 *
 * A refused route fails inside OkHttp before any socket opens, and shows nowhere but as MapLibre's
 * "Other" error: the app's `map request` line logs as each request starts, before OkHttp connects,
 * so it still appears. MapLibre never retries "Other", so the keep stalls and fails after 30 s.
 * To see why a request failed, log the exception around `chain.proceed` in [ToLocal].
 *
 * The boxes are synthetic, near 0° N 0° E or 10° N 20° E, and every order is the test's own.
 */
class StreetsKeepTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private val host = TileHost()
    private val server = MockWebServer()

    /** The tile host's certificate, for 127.0.0.1 alone. */
    private val certificate = HeldCertificate.Builder().addSubjectAlternativeName("127.0.0.1").build()
    private val strangers: MutableList<String> = Collections.synchronizedList(mutableListOf())

    private val regions = MapLibreOfflineRegions(context, Dispatchers.Main, Dispatchers.IO, LogcatLog(MAP_LOG_TAG))
    private val keeper = KeptStreets(regions, LogcatLog(MAP_LOG_TAG))
    private val orders = MutableStateFlow<StreetsOrder?>(null)
    private val reports = Channel<MapIntent>(Channel.UNLIMITED)

    /** The areas told last before the end [ended] read; null when none were. */
    private var heldAtEnd: List<StreetsHeld>? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    @BeforeEach
    fun startHost() {
        server.dispatcher = host
        server.useHttps(
            HandshakeCertificates
                .Builder()
                .heldCertificate(certificate)
                .build()
                .sslSocketFactory(),
        )
        server.start()
        // The app's client, its dispatcher and so its request limit included, trusting the host alone.
        val trusted = HandshakeCertificates.Builder().addTrustedCertificate(certificate.certificate).build()
        val client =
            MapLibreSetup
                .client(ToLocal(server.port, strangers))
                .newBuilder()
                .sslSocketFactory(trusted.sslSocketFactory(), trusted.trustManager)
                .build()
        runBlocking {
            withContext(Dispatchers.Main) {
                MapLibreSetup.ensure(context)
                HttpRequestUtil.setOkHttpClient(client)
            }
            keeper.clear()
        }
        scope.launch { keeper.follow(orders) { reports.trySend(it) } }
    }

    @AfterEach
    fun stopHost() {
        scope.cancel()
        runBlocking {
            keeper.clear()
            withContext(Dispatchers.Main) { HttpRequestUtil.setOkHttpClient(MapLibreSetup.client()) }
        }
        server.close()
        assertEquals(emptyList<String>(), strangers.toList())
    }

    @Test
    fun `streets keep fetches one tile per zoom when the box sits inside one tile`() =
        runBlocking {
            orders.value = order(id = 1u, top = 4u)

            assertEquals(StreetsEnd.Kept, ended(1u))
            assertEquals(5, host.tiles.size)
            val held = told().single()
            val order = order(id = 1u, top = 4u)
            assertEquals(
                StreetsHeld(
                    id = held.id,
                    tiles = 5u,
                    of = 5u,
                    topZoom = 4u,
                    bytes = held.bytes,
                    lat = order.lat,
                    lon = order.lon,
                    meters = order.meters,
                    keptUnix = order.keptUnix,
                ),
                held,
            )
        }

    @Test
    fun `streets keep fetches every tile of the box with at most four in flight`() =
        runBlocking {
            val order = order(id = 2u, top = WIDE_TOP, north = WIDE_NORTH, east = WIDE_EAST)
            orders.value = order

            assertEquals(StreetsEnd.Kept, ended(2u))
            Log.i(TAG, "tiles ${host.tiles.size} of ${order.tiles}, at most ${host.most.get()} in flight")
            Log.i(TAG, "zooms in request order: ${host.tiles.map { it.first }}")
            assertEquals(order.tiles.toInt(), host.tiles.size)
            assertTrue(host.most.get() <= 4, "at most 4 tile requests in flight, not ${host.most.get()}")
        }

    @Test
    fun `streets keep names the app in every request`() =
        runBlocking {
            orders.value = order(id = 3u, top = 4u)

            assertEquals(StreetsEnd.Kept, ended(3u))
            assertTrue(host.agents.isNotEmpty())
            assertEquals(emptyList<String>(), host.agents.filterNot { it.startsWith("wartui/") })
        }

    @Test
    fun `streets keep stops asking when its order leaves`() =
        runBlocking {
            host.tileDelayMs = 300
            orders.value = order(id = 5u, top = WIDE_TOP, north = WIDE_NORTH, east = WIDE_EAST)
            withTimeout(DEADLINE) { while (host.tiles.size < 4) delay(50) }

            orders.value = null
            // The requests in flight as it stops still land.
            delay(1_000)
            val asked = host.tiles.size
            delay(2_000)

            assertEquals(asked, host.tiles.size)
            assertTrue(host.most.get() <= 4, "at most 4 tile requests in flight, not ${host.most.get()}")
            assertTrue(asked < slippyCount(TINY_SOUTH, TINY_WEST, WIDE_NORTH, WIDE_EAST, WIDE_TOP.toInt()))
            assertEquals(emptyList<MapIntent>(), drained().filterIsInstance<MapIntent.StreetsEnded>())
        }

    @Test
    fun `streets keep still ends kept when the held streets are read during it`() =
        runBlocking {
            host.tileDelayMs = 100
            orders.value = order(id = 8u, top = WIDE_TOP, north = WIDE_NORTH, east = WIDE_EAST)
            withTimeout(DEADLINE) { while (host.tiles.size < 4) delay(50) }

            // Each read lists the region downloading, as MapLibre's setup and the map page do.
            repeat(3) {
                keeper.refreshHeld()
                delay(100)
            }

            assertEquals(StreetsEnd.Kept, ended(8u))
        }

    @Test
    fun `streets keep replaces the area its order names only once it ends kept`() =
        runBlocking {
            orders.value = order(id = 9u, top = 4u)
            assertEquals(StreetsEnd.Kept, ended(9u))
            val firstHeld = told()
            val first = regions.regions()?.map { it.id }
            assertEquals(1, first?.size)
            // Its metadata, read again from MapLibre, marks it finished.
            assertEquals(listOf(true), regions.regions()?.map { it.plan?.done })
            val named = firstHeld.single().id

            // A keep canceled partway leaves the first area as it was, though its order names it.
            host.tileDelayMs = 300
            orders.value = order(id = 10u, top = WIDE_TOP, north = WIDE_NORTH, east = WIDE_EAST, replaces = named)
            withTimeout(DEADLINE) { while (host.tiles.size < 5 + 4) delay(50) }
            drained()
            orders.value = null
            assertEquals(firstHeld, held())
            assertEquals(first, regions.regions()?.map { it.id })

            // A keep that ends kept replaces it.
            host.tileDelayMs = 0
            orders.value = order(id = 11u, top = 4u, replaces = named)
            assertEquals(StreetsEnd.Kept, ended(11u))
            // The old area goes, and what the phone holds is told, before the end is.
            val lastHeld = told()
            val last = regions.regions()?.map { it.id }
            assertEquals(1, last?.size)
            assertTrue(last != first, "the new keep's region, not the first's")
            assertEquals(last?.map { it.toULong() }, lastHeld.map { it.id })
        }

    @Test
    fun `streets keep adds an area and leaves the first when its order replaces none`() =
        runBlocking {
            orders.value = order(id = 12u, top = 4u)
            assertEquals(StreetsEnd.Kept, ended(12u))
            val first = told().single()

            // A second keep elsewhere, with a later time, adds.
            orders.value = order(id = 13u, top = 4u, south = 10.1, west = 20.1, north = 10.11, east = 20.11, keptUnix = KEPT + 60)
            assertEquals(StreetsEnd.Kept, ended(13u))

            val both = told()
            assertEquals(2, both.size)
            // Bytes aside: MapLibre may count a tile both regions share in each.
            assertTrue(both.any { it.id == first.id && it.tiles == first.tiles }, "the first area as it was, not $both")
            assertEquals(listOf(KEPT, KEPT + 60), both.map { it.keptUnix })
            assertEquals(2, regions.regions()?.size)
        }

    @Test
    fun `streets keep drops only the area its order replaces and leaves the others`() =
        runBlocking {
            orders.value = order(id = 14u, top = 4u)
            assertEquals(StreetsEnd.Kept, ended(14u))
            val first = told().single()
            orders.value = order(id = 15u, top = 4u, south = 10.1, west = 20.1, north = 10.11, east = 20.11)
            assertEquals(StreetsEnd.Kept, ended(15u))
            val second = told().single { it.id != first.id }

            // A third keep, near the first's center, replaces the first alone.
            orders.value = order(id = 16u, top = 4u, replaces = first.id, keptUnix = KEPT + 120)
            assertEquals(StreetsEnd.Kept, ended(16u))

            val left = told()
            assertEquals(2, left.size)
            assertTrue(left.any { it.id == second.id && it.tiles == second.tiles }, "the second area as it was, not $left")
            assertTrue(left.none { it.id == first.id }, "the first area gone, not $left")
            assertEquals(left.map { it.id }.sorted(), regions.regions()?.map { it.id.toULong() }?.sorted())
        }

    @Test
    fun `streets keep stops at the byte cap`() =
        runBlocking {
            // Slow, so the cap comes well before the last tile while four requests are still at the host.
            host.tileDelayMs = 300
            // Random letters, so the body does not compress to nearly nothing in MapLibre's database.
            host.tileBody = Random(TAG.hashCode()).let { random -> String(CharArray(2_000) { 'a' + random.nextInt(26) }) }
            // Four requests in flight stop it 2 MiB short, so it stops once 6,000 bytes land. MapLibre
            // reports bytes per batch of 64 resources, and the region's glyph ranges fill the first,
            // so it caps at the second batch, well short of the box.
            val cap = 4uL * 512u * 1024u + 6_000u
            orders.value = order(id = 6u, top = WIDE_TOP, north = WIDE_NORTH, east = WIDE_EAST, maxBytes = cap)

            assertEquals(StreetsEnd.Capped, ended(6u))
            // The requests sent as it stops still land: MapLibre cancels one at a time, and each
            // cancel frees a slot that a request not yet canceled takes, within the four.
            delay(1_000)
            val asked = host.tiles.size
            delay(2_000)
            Log.i(TAG, "capped: tiles $asked, at most ${host.most.get()} in flight")
            assertEquals(asked, host.tiles.size)
            assertTrue(host.most.get() <= 4, "at most 4 tile requests in flight, not ${host.most.get()}")
            assertTrue(asked < slippyCount(TINY_SOUTH, TINY_WEST, WIDE_NORTH, WIDE_EAST, WIDE_TOP.toInt()))
        }

    @Test
    fun `streets keep clear leaves no region`() =
        runBlocking {
            orders.value = order(id = 7u, top = 4u)
            assertEquals(StreetsEnd.Kept, ended(7u))

            keeper.clear()

            assertEquals(emptyList<KeptRegion>(), regions.regions())
            assertEquals(MapIntent.StreetsHeld(emptyList()), drained().last())
        }

    /** The next areas the keeper tells, waiting for them. */
    private suspend fun held(): List<StreetsHeld> =
        withTimeout(DEADLINE) {
            var held: List<StreetsHeld>? = null
            while (held == null) {
                val report = reports.receive()
                if (report is MapIntent.StreetsHeld) held = report.v1
            }
            held
        }

    /** What the keeper has told and the test has not read. */
    private fun drained(): List<MapIntent> = generateSequence { reports.tryReceive().getOrNull() }.toList()

    /** How keep [id] ends, waiting for it. It keeps the areas told before the end for [told]. */
    private suspend fun ended(id: ULong): StreetsEnd =
        withTimeout(DEADLINE) {
            var end: StreetsEnd? = null
            var held: List<StreetsHeld>? = null
            while (end == null) {
                val report = reports.receive()
                if (report is MapIntent.StreetsHeld) held = report.v1
                if (report is MapIntent.StreetsEnded && report.id == id) end = report.end
            }
            heldAtEnd = held
            end
        }

    /** The areas told before the last end [ended] read: a keep tells them first, so the core places the next against them. */
    private fun told(): List<StreetsHeld> = checkNotNull(heldAtEnd) { "no areas told before the end" }

    private fun order(
        id: ULong,
        top: UByte,
        south: Double = TINY_SOUTH,
        west: Double = TINY_WEST,
        north: Double = TINY_NORTH,
        east: Double = TINY_EAST,
        maxBytes: ULong = 50_000_000u,
        replaces: ULong? = null,
        keptUnix: Long = KEPT,
    ) = StreetsOrder(
        id = id,
        lat = (south + north) / 2,
        lon = (west + east) / 2,
        meters = 1_000.0,
        keptUnix = keptUnix,
        replaces = replaces,
        south = south,
        west = west,
        north = north,
        east = east,
        minZoom = 0u,
        topZoom = top,
        tiles = slippyCount(south, west, north, east, top.toInt()).toUInt(),
        maxBytes = maxBytes,
        parallel = 4u,
    )

    /** Every tile request [host] answers, by `z/x/y`, and the most in flight at once. */
    private class TileHost : Dispatcher() {
        val tiles: MutableList<Triple<Int, Int, Int>> = Collections.synchronizedList(mutableListOf())
        val agents: MutableList<String> = Collections.synchronizedList(mutableListOf())
        val inFlight = AtomicInteger()
        val most = AtomicInteger()

        @Volatile var tileDelayMs = 20L

        @Volatile var tileBody = "tile"

        override fun dispatch(request: RecordedRequest): MockResponse {
            agents.add(request.headers["User-Agent"].orEmpty())
            val path = request.url.encodedPath
            TILE.matchEntire(path)?.let { match ->
                val (z, x, y) = match.destructured
                tiles.add(Triple(z.toInt(), x.toInt(), y.toInt()))
                val now = inFlight.incrementAndGet()
                most.accumulateAndGet(now, ::maxOf)
                try {
                    Thread.sleep(tileDelayMs)
                } finally {
                    inFlight.decrementAndGet()
                }
                return MockResponse(code = 200, body = tileBody)
            }
            return if (path.startsWith("/fonts/")) MockResponse(code = 200) else MockResponse(code = 404)
        }

        companion object {
            val TILE = Regex("""/planet/latest/(\d+)/(\d+)/(\d+)\.pbf""")
        }
    }

    /** Sends each request for OpenFreeMap's host to [port] on the device, and fails any other. */
    private class ToLocal(
        private val port: Int,
        private val strangers: MutableList<String>,
    ) : Interceptor {
        override fun intercept(chain: Interceptor.Chain): Response {
            val url = chain.request().url
            if (url.host != OPENFREEMAP) {
                strangers.add(url.host)
                throw IOException("the test answers only $OPENFREEMAP")
            }
            val local =
                url
                    .newBuilder()
                    .scheme("https")
                    .host("127.0.0.1")
                    .port(port)
                    .build()
            return chain.proceed(
                chain
                    .request()
                    .newBuilder()
                    .url(local)
                    .build(),
            )
        }
    }

    private companion object {
        const val OPENFREEMAP = "tiles.openfreemap.org"
        val DEADLINE = 60.seconds

        const val TINY_SOUTH = 0.1
        const val TINY_WEST = 0.1
        const val TINY_NORTH = 0.11
        const val TINY_EAST = 0.11

        /** A box from the tiny one's south-west corner, tens of tiles at [WIDE_TOP]. */
        const val WIDE_NORTH = 1.6
        const val WIDE_EAST = 1.6
        const val WIDE_TOP: UByte = 10u

        /** A keep's time, in Unix seconds: any fixed one. */
        const val KEPT = 1_700_000_000L

        const val TAG = "StreetsKeepTest"

        /** The slippy-map tiles of every zoom 0 to [top] that meet the box. */
        fun slippyCount(
            south: Double,
            west: Double,
            north: Double,
            east: Double,
            top: Int,
        ): Int =
            (0..top).sumOf { z ->
                val n = 1 shl z
                (column(east, n) - column(west, n) + 1) * (row(south, n) - row(north, n) + 1)
            }

        fun column(
            lon: Double,
            n: Int,
        ): Int = floor(fraction(lon, n)).toInt().coerceIn(0, n - 1)

        fun row(
            lat: Double,
            n: Int,
        ): Int = floor(rowFraction(lat, n)).toInt().coerceIn(0, n - 1)

        /** How many tiles of [n] lie west of [lon]. */
        fun fraction(
            lon: Double,
            n: Int,
        ): Double = (lon + 180.0) / 360.0 * n

        /** How many tiles of [n] lie north of [lat], in Web Mercator. */
        fun rowFraction(
            lat: Double,
            n: Int,
        ): Double {
            val rad = lat * PI / 180.0
            return (1.0 - ln(tan(rad) + 1.0 / cos(rad)) / PI) / 2.0 * n
        }
    }
}
