package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.territoryText
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.TestTimeSource

class MapBenchTest {
    /** A drawing of [cells], the core's text for a view, as the follower publishes one. */
    private fun drawing(cells: String) =
        TerritoryDrawing(
            id = 7L,
            cells = cells,
            grid = GeoJson.EMPTY,
            drawZoom = 0.0,
            mergeZoom = 0.0,
            closest = false,
        )

    private val oneCell = territoryText("#112233")

    /** A tile of the cells' source, its coordinates numbers no other part of a line holds. */
    private fun tile(n: Int) = BenchTile(x = 7_001 + n, y = 8_001 + n, z = 9_001 + n, wrap = 0, overscaledZ = 9_001 + n)

    /** A frame of [ms], as MapLibre gives its time, in seconds. */
    private fun MapBench.frameOf(
        ms: Double,
        fully: Boolean = false,
    ) = frame(fully = fully, encodingS = ms / 1000.0, renderingS = 0.0, drawCalls = 1, memBuffers = 1)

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
        bench.frame(fully = false, encodingS = 0.002, renderingS = 0.003, drawCalls = 12, memBuffers = 4096)
        bench.frame(fully = false, encodingS = 0.010, renderingS = 0.010, drawCalls = 40, memBuffers = 8192)

        bench.idle()
        bench.idle()

        assertEquals(
            listOf(
                "frames cause=idle territory=none n=2 p50_ms=8.0 p90_ms=20.0 p99_ms=20.0 over_16_7=1 over_33_3=0 " +
                    "max_ms=20.0 max_draw_calls=40 mem_buffers=8192",
            ),
            lines,
        )
    }

    @Test
    fun `map bench logs the render times once when a full frame follows a set with a rest`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        val drawn = drawing(oneCell)
        val rest = clock.markNow()
        clock += 30.milliseconds
        bench.territorySet(cells = 2.milliseconds, grid = 1.milliseconds, drawing = drawn, rest = rest)
        clock += 5.milliseconds
        bench.frame(fully = false, encodingS = 0.001, renderingS = 0.001, drawCalls = 1, memBuffers = 1)
        clock += 3.milliseconds
        bench.frame(fully = false, encodingS = 0.001, renderingS = 0.001, drawCalls = 1, memBuffers = 1)
        clock += 2.milliseconds

        bench.frame(fully = true, encodingS = 0.001, renderingS = 0.001, drawCalls = 1, memBuffers = 1)
        bench.frame(fully = true, encodingS = 0.001, renderingS = 0.001, drawCalls = 1, memBuffers = 1)

        assertEquals(
            listOf(
                "set set_ms=3.0 cells_ms=2.0 grid_ms=1.0 cells_chars=${drawn.cells.length} grid_chars=${GeoJson.EMPTY.length}",
                "rendered set_to_frame_ms=5.0 set_to_rendered_ms=10.0 rest_to_frame_ms=35.0 rest_to_rendered_ms=40.0",
            ),
            lines,
        )
    }

    @Test
    fun `map bench takes the first frame's times from the full frame when it comes first`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        clock += 4.milliseconds

        bench.frame(fully = true, encodingS = 0.0, renderingS = 0.0, drawCalls = 0, memBuffers = 0)

        assertEquals("rendered set_to_frame_ms=4.0 set_to_rendered_ms=4.0", lines.last())
    }

    @Test
    fun `map bench logs no rest time when the drawing set answers no rest`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        val rest = clock.markNow()
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = rest)
        bench.frame(fully = true, encodingS = 0.0, renderingS = 0.0, drawCalls = 0, memBuffers = 0)
        lines.clear()

        // A rest was seen, but this drawing answers a change to the overlay alone.
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        clock += 2.milliseconds
        bench.frame(fully = false, encodingS = 0.0, renderingS = 0.0, drawCalls = 0, memBuffers = 0)
        clock += 5.milliseconds
        bench.frame(fully = true, encodingS = 0.0, renderingS = 0.0, drawCalls = 0, memBuffers = 0)

        assertEquals("rendered set_to_frame_ms=2.0 set_to_rendered_ms=7.0", lines.last())
    }

    @Test
    fun `map bench logs frames as territory none when an empty view's drawing is set`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        val empty = drawing(territoryText())
        // A read of an empty view gives a new drawing, not the None one.
        assertNotEquals(TerritoryDrawing.None, empty)

        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = empty, rest = null)
        bench.frame(fully = false, encodingS = 0.001, renderingS = 0.001, drawCalls = 1, memBuffers = 1)
        bench.idle()

        assertTrue(lines.last().startsWith("frames cause=idle territory=none "), lines.last())
    }

    @Test
    fun `map bench logs frames as territory drawn when a drawing holds a cell`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())

        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.frame(fully = false, encodingS = 0.001, renderingS = 0.001, drawCalls = 1, memBuffers = 1)
        bench.idle()

        assertTrue(lines.last().startsWith("frames cause=idle territory=drawn "), lines.last())
    }

    @Test
    fun `map bench logs shown at the first frame after every tile parsed`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        val rest = clock.markNow()
        clock += 20.milliseconds
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = rest)
        clock += 3.milliseconds
        bench.frameOf(4.0, fully = true)
        clock += 100.milliseconds
        bench.tile(TileParse.Start, tile(1))
        bench.tile(TileParse.Start, tile(2))
        clock += 50.milliseconds
        bench.tile(TileParse.End, tile(1))
        clock += 10.milliseconds
        bench.tile(TileParse.End, tile(2))
        clock += 40.milliseconds

        bench.frameOf(120.0)
        bench.frameOf(5.0)

        assertEquals(
            listOf(
                "rendered set_to_frame_ms=3.0 set_to_rendered_ms=3.0 rest_to_frame_ms=23.0 rest_to_rendered_ms=23.0",
                "shown set_to_parsed_ms=163.0 set_to_shown_ms=203.0 rest_to_shown_ms=223.0 tiles=2 max_frame_ms=120.0 over_33_3=1",
            ),
            lines.drop(1),
        )
    }

    @Test
    fun `map bench logs no rest time in shown when the drawing set answers no rest`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        clock += 7.milliseconds
        bench.tile(TileParse.End, tile(1))

        bench.frameOf(2.0)

        assertEquals("shown set_to_parsed_ms=7.0 set_to_shown_ms=7.0 tiles=1 max_frame_ms=2.0 over_33_3=0", lines.last())
    }

    @Test
    fun `map bench logs no shown when a frame comes before parsing ends`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.tile(TileParse.Start, tile(2))
        bench.tile(TileParse.End, tile(1))

        bench.frameOf(2.0, fully = true)
        bench.frameOf(2.0)

        assertTrue(lines.none { it.startsWith("shown") }, lines.toString())
    }

    @Test
    fun `map bench waits for a later tile when its parse starts after the others ended`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.tile(TileParse.End, tile(1))
        bench.tile(TileParse.Start, tile(2))
        bench.frameOf(2.0)
        clock += 40.milliseconds
        bench.tile(TileParse.End, tile(2))

        bench.frameOf(2.0)

        val shown = lines.filter { it.startsWith("shown") }
        assertEquals(1, shown.size, lines.toString())
        assertTrue(shown.single().startsWith("shown set_to_parsed_ms=40.0 "), shown.toString())
        assertTrue(" tiles=2 " in shown.single(), shown.toString())
    }

    @Test
    fun `map bench marks shown overlapped when its set came while another waited`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.tile(TileParse.End, tile(1))

        bench.frameOf(2.0)

        val shown = lines.filter { it.startsWith("shown set_to_parsed_ms=") }
        assertEquals(1, shown.size, lines.toString())
        assertTrue(shown.single().endsWith(" overlapped"), shown.toString())
    }

    @Test
    fun `map bench leaves shown unmarked when no set waited before it`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.tile(TileParse.End, tile(1))

        bench.frameOf(2.0)

        val shown = lines.single { it.startsWith("shown set_to_parsed_ms=") }
        assertFalse(shown.contains("overlapped"), shown)
    }

    @Test
    fun `map bench ends a tile's parse when it errs or is cancelled`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.tile(TileParse.Start, tile(2))
        bench.tile(TileParse.Start, tile(3))
        bench.tile(TileParse.Dropped, tile(2))
        bench.tile(TileParse.End, tile(1))
        clock += 9.milliseconds
        bench.tile(TileParse.Dropped, tile(3))

        bench.frameOf(2.0)

        assertEquals("shown set_to_parsed_ms=9.0 set_to_shown_ms=9.0 tiles=1 max_frame_ms=2.0 over_33_3=0", lines.last())
    }

    @Test
    fun `map bench ignores a parse end whose start came before the set`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.End, tile(1))

        bench.frameOf(2.0)

        assertTrue(lines.none { it.startsWith("shown") }, lines.toString())
    }

    @Test
    fun `map bench logs shown superseded when a set follows one still parsing`() {
        val lines = mutableListOf<String>()
        val clock = TestTimeSource()
        val bench = MapBench(BenchLog { lines += it() }, clock)
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.frameOf(200.0)

        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        // The first set's tile ends, and its 200 ms frame stays with it.
        bench.tile(TileParse.End, tile(1))
        bench.tile(TileParse.Start, tile(2))
        clock += 4.milliseconds
        bench.tile(TileParse.End, tile(2))
        bench.frameOf(3.0)

        assertEquals(
            listOf(
                "shown superseded",
                "shown set_to_parsed_ms=4.0 set_to_shown_ms=4.0 tiles=1 max_frame_ms=3.0 over_33_3=0 overlapped",
            ),
            lines.filter { it.startsWith("shown") },
        )
    }

    @Test
    fun `map bench logs shown unparsed when a set follows one whose parse never started`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(territoryText()), rest = null)
        bench.frameOf(2.0, fully = true)
        bench.frameOf(2.0, fully = true)

        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)

        assertEquals(listOf("shown unparsed"), lines.filter { it.startsWith("shown") })
    }

    @Test
    fun `map bench logs no tile's coordinates`() {
        val lines = mutableListOf<String>()
        val bench = MapBench(BenchLog { lines += it() }, TestTimeSource())
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.territorySet(cells = 1.milliseconds, grid = 1.milliseconds, drawing = drawing(oneCell), rest = null)
        bench.tile(TileParse.Start, tile(1))
        bench.tile(TileParse.Start, tile(2))
        bench.tile(TileParse.Dropped, tile(2))
        bench.tile(TileParse.End, tile(1))
        bench.frameOf(2.0, fully = true)
        bench.idle()

        assertTrue(lines.any { it.startsWith("shown set_to_parsed_ms=") }, lines.toString())
        for (n in 1..2) {
            val tile = tile(n)
            for (coordinate in listOf(tile.x, tile.y, tile.z)) {
                assertFalse(lines.any { it.contains(coordinate.toString()) }, "$coordinate in $lines")
            }
        }
    }
}
