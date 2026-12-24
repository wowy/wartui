package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.appcore.BenchLog
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.TestTimeSource

class MapBenchTest {
    /** A tile of the territories' source, its coordinates numbers no other part of a line holds. */
    private fun tile(n: Int) = TileId(x = 7_001 + n, y = 8_001 + n, z = 9_001 + n, wrap = 0, overscaledZ = 9_001 + n)

    /** A frame of [ms], as MapLibre gives its time, in seconds. */
    private fun MapBench.frameOf(ms: Double) = frame(encodingS = ms / 1000.0, renderingS = 0.0, drawCalls = 1, memBuffers = 1)

    private fun counts(vararg frames: Double): IntArray {
        val counts = IntArray(FRAME_EDGES_MS.size + 1)
        for (ms in frames) counts[bucketOf(ms)]++
        return counts
    }

    @Test
    fun `bucket of a frame is the first whose edge lies past it`() {
        assertEquals(0, bucketOf(0.0))
        assertEquals(0, bucketOf(3.9))
        assertEquals(1, bucketOf(4.0))
        assertEquals(4, bucketOf(16.7))
        assertEquals(8, bucketOf(100.0))
        assertEquals(8, bucketOf(500.0))
    }

    @Test
    fun `percentile is its bucket's upper edge`() {
        // 90 frames under 8 ms, 9 under 16.7 ms, one of 40 ms.
        val frames = DoubleArray(90) { 5.0 } + DoubleArray(9) { 14.0 } + doubleArrayOf(40.0)
        val counts = counts(*frames)

        assertEquals(8.0, percentile(counts, 0.5, maxMs = 40.0))
        assertEquals(8.0, percentile(counts, 0.9, maxMs = 40.0))
        assertEquals(16.7, percentile(counts, 0.99, maxMs = 40.0))
        assertEquals(40.0, percentile(counts, 1.0, maxMs = 40.0))
    }

    @Test
    fun `percentile is the longest frame when it lies under the bucket's edge`() {
        assertEquals(5.0, percentile(counts(5.0, 5.0), 0.5, maxMs = 5.0))
    }

    @Test
    fun `percentile is the longest frame in the open bucket`() {
        assertEquals(250.0, percentile(counts(250.0), 0.5, maxMs = 250.0))
    }

    @Test
    fun `percentile is zero with no frames`() {
        assertEquals(0.0, percentile(IntArray(FRAME_EDGES_MS.size + 1), 0.5, maxMs = 0.0))
    }

    @Test
    fun `frames at or over an edge count from its bucket up`() {
        val counts = counts(10.0, 16.6, 16.7, 20.0, 33.2, 33.3, 120.0)

        assertEquals(5, atOrOver(counts, FRAME_60_MS))
        assertEquals(2, atOrOver(counts, FRAMES_60_TWO_MS))
    }

    @Test
    fun `frame stats sum up the frames since the last clear`() {
        val stats = FrameStats()
        stats.add(5.0, drawCalls = 10, memBuffers = 100)
        stats.add(20.0, drawCalls = 30, memBuffers = 200)
        stats.add(40.0, drawCalls = 20, memBuffers = 300)

        val summary = stats.summary()
        stats.clear()

        assertEquals(
            FrameSummary(
                count = 3,
                p50 = 25.0,
                p90 = 40.0,
                p99 = 40.0,
                over16 = 2,
                over33 = 1,
                maxMs = 40.0,
                maxDrawCalls = 30,
                memBuffers = 300,
            ),
            summary,
        )
        assertNull(stats.summary())
    }

    @Test
    fun `map bench logs the frames since the last idle when the camera idles`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        // MapLibre gives seconds.
        bench.frame(encodingS = 0.002, renderingS = 0.003, drawCalls = 12, memBuffers = 4096)
        bench.frame(encodingS = 0.010, renderingS = 0.010, drawCalls = 40, memBuffers = 8192)

        bench.idle()
        bench.idle()

        assertEquals(
            listOf(
                "frames cause=idle territory=none n=2 p50_ms=8.0 p90_ms=20.0 p99_ms=20.0 over_16_7=1 over_33_3=0 " +
                    "max_ms=20.0 max_draw_calls=40 mem_buffers=8192",
            ),
            lines.filter { it.startsWith("frames") },
        )
    }

    /** A jump whose camera events MapLibre delivers after it: its move start and idle [restMs] on. */
    private fun MapBench.jumpAndRest(
        clock: TestTimeSource,
        restMs: Int,
    ) {
        val jump = jumping()
        moveStarted()
        clock += restMs.milliseconds
        idle()
        jumped(jump)
    }

    private fun List<String>.arrived() = filter { it.startsWith("arrived") }

    @Test
    fun `map bench logs one arrival when the camera moves after a jump's tiles parsed`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.jumpAndRest(clock, restMs = 5)
        bench.tile(TileStep.ParseStarted, tile(1))
        bench.tile(TileStep.ParseStarted, tile(2))
        clock += 20.milliseconds
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.frameOf(40.0)
        clock += 10.milliseconds
        bench.tile(TileStep.ParseEnded, tile(2))
        clock += 8.milliseconds
        bench.frameOf(4.0)
        // After the cells are on screen, so in neither count.
        bench.frameOf(90.0)
        assertEquals(emptyList<String>(), lines.arrived())

        bench.moveStarted()
        bench.moveStarted()

        assertEquals(
            listOf(
                "arrived jump_to_parsed_ms=35.0 jump_to_shown_ms=43.0 rest_to_shown_ms=38.0 " +
                    "tiles=2 max_frame_ms=40.0 over_33_3=1",
            ),
            lines.arrived(),
        )
    }

    @Test
    fun `map bench keeps a jump's arrival open when its idle comes inside the jump`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        val jump = bench.jumping()
        bench.moveStarted()
        bench.idle()
        bench.jumped(jump)
        bench.tile(TileStep.ParseStarted, tile(1))
        clock += 7.milliseconds
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.frameOf(2.0)

        bench.jumping()

        assertEquals(
            listOf(
                "arrived jump_to_parsed_ms=7.0 jump_to_shown_ms=7.0 rest_to_shown_ms=7.0 tiles=1 max_frame_ms=2.0 over_33_3=0",
            ),
            lines.arrived(),
        )
    }

    @Test
    fun `map bench keeps a jump's arrival open when its idle comes after it was delivered`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        val jump = bench.jumping()
        bench.jumped(jump)
        clock += 3.milliseconds
        bench.moveStarted()
        bench.idle()

        assertEquals(emptyList<String>(), lines.arrived())
    }

    @Test
    fun `map bench keeps a jump's arrival open when it interrupts a move`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        val jump = bench.jumping()
        // The interrupted move's idle, then the jump's own start and idle.
        bench.idle()
        bench.moveStarted()
        bench.idle()
        bench.jumped(jump)
        assertEquals(emptyList<String>(), lines.arrived())

        bench.idle()

        assertEquals(listOf("arrived none"), lines.arrived())
    }

    @Test
    fun `map bench keeps an arrival open through a quiet gap when more tiles parse after it`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.jumpAndRest(clock, restMs = 0)
        bench.tile(TileStep.ParseStarted, tile(1))
        clock += 10.milliseconds
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.frameOf(2.0)
        clock += 500.milliseconds
        bench.frameOf(2.0)
        bench.tile(TileStep.ParseStarted, tile(1))
        clock += 90.milliseconds
        bench.tile(TileStep.ParseEnded, tile(1))
        clock += 5.milliseconds
        bench.frameOf(3.0)

        bench.released()

        assertEquals(
            listOf(
                "arrived jump_to_parsed_ms=600.0 jump_to_shown_ms=605.0 rest_to_shown_ms=605.0 " +
                    "tiles=2 max_frame_ms=3.0 over_33_3=0",
            ),
            lines.arrived(),
        )
    }

    @Test
    fun `map bench logs an arrival from the idle alone when no jump brought it`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.idle()
        bench.tile(TileStep.ParseStarted, tile(1))
        clock += 6.milliseconds
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.frameOf(2.0)

        bench.moveStarted()

        assertEquals(listOf("arrived rest_to_shown_ms=6.0 tiles=1 max_frame_ms=2.0 over_33_3=0"), lines.arrived())
    }

    @Test
    fun `map bench logs an arrival as none when no tile parsed`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.jumpAndRest(clock, restMs = 2)
        bench.frameOf(2.0)

        bench.jumping()

        assertEquals(listOf("arrived none"), lines.arrived())
    }

    @Test
    fun `map bench leaves a parse out of an arrival when it started before the jump`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.idle()
        bench.tile(TileStep.ParseStarted, tile(1))
        bench.jumpAndRest(clock, restMs = 2)
        lines.clear()
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.frameOf(2.0)

        bench.moveStarted()

        assertEquals(listOf("arrived none"), lines.arrived())
    }

    @Test
    fun `map bench marks an arrival unfinished when a tile was still parsing at its close`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.jumpAndRest(clock, restMs = 0)
        bench.tile(TileStep.ParseStarted, tile(1))
        bench.tile(TileStep.ParseStarted, tile(2))
        clock += 9.milliseconds
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.frameOf(2.0)

        bench.moveStarted()

        assertEquals(
            listOf(
                "arrived jump_to_parsed_ms=9.0 jump_to_shown_ms=9.0 rest_to_shown_ms=9.0 " +
                    "tiles=1 max_frame_ms=2.0 over_33_3=0 unfinished",
            ),
            lines.arrived(),
        )
    }

    @Test
    fun `map bench counts the newest source's tiles alone when a new one replaces it`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.territories(drawn = true)
        bench.jumpAndRest(clock, restMs = 0)
        bench.tile(TileStep.ParseStarted, tile(1))
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.tile(TileStep.ParseStarted, tile(2))
        bench.frameOf(2.0)

        // A commit: the surface passes the new source's tiles alone from here.
        clock += 50.milliseconds
        bench.territories(drawn = true)
        bench.tile(TileStep.ParseStarted, tile(3))
        clock += 10.milliseconds
        bench.tile(TileStep.ParseEnded, tile(3))
        bench.frameOf(2.0)
        bench.moveStarted()

        assertEquals(
            listOf("arrived jump_to_parsed_ms=60.0 jump_to_shown_ms=60.0 rest_to_shown_ms=60.0 tiles=1 max_frame_ms=2.0 over_33_3=0"),
            lines.arrived(),
        )
    }

    @Test
    fun `map bench names its frames drawn while the territories are on the map`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.territories(drawn = true)
        bench.frameOf(2.0)
        bench.idle()
        bench.territories(drawn = false)
        bench.frameOf(2.0)
        bench.idle()

        assertEquals(
            listOf("territory=drawn", "territory=none"),
            lines.filter { it.startsWith("frames") }.map { it.split(" ")[2] },
        )
    }

    @Test
    fun `map bench drops a tile from an arrival when its request fails or is canceled`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.idle()
        bench.tile(TileStep.Requested, tile(1))
        (1..3).forEach { bench.tile(TileStep.ParseStarted, tile(it)) }
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.tile(TileStep.Failed, tile(2))
        bench.tile(TileStep.Canceled, tile(3))
        bench.frameOf(2.0)

        bench.moveStarted()

        assertEquals(listOf("arrived rest_to_shown_ms=0.0 tiles=1 max_frame_ms=2.0 over_33_3=0"), lines.arrived())
    }

    @Test
    fun `map bench logs no tile's coordinates`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.idle()
        (1..2).forEach { bench.tile(TileStep.ParseStarted, tile(it)) }
        bench.tile(TileStep.ParseEnded, tile(1))
        bench.frameOf(2.0)
        bench.released()

        assertTrue(lines.any { it.startsWith("arrived rest_to_shown_ms=") }, lines.toString())
        for (n in 1..2) {
            val tile = tile(n)
            for (coordinate in listOf(tile.x, tile.y, tile.z)) {
                assertFalse(lines.any { it.contains(coordinate.toString()) }, "$coordinate in $lines")
            }
        }
    }
}
