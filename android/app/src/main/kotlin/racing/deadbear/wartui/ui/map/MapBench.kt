package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.benchMs
import kotlin.math.ceil
import kotlin.time.Duration
import kotlin.time.TimeMark
import kotlin.time.TimeSource
import kotlin.time.measureTime

/**
 * What the bench build measures on the map, for [MapLibreSurface], which makes one only in a
 * bench build. It names no MapLibre type, so it runs in a JVM test. The surface calls it on the
 * main thread, where MapLibre calls its listeners.
 *
 * MapLibre renders on its own GL thread, which `dumpsys gfxinfo` does not see, so each frame's
 * time is MapLibre's own: its encoding and rendering time on the CPU, without the GPU's work or
 * the wait for vsync. Each frame goes into [FrameStats], and each camera idle logs the frames
 * since the last one. Nothing else runs per frame.
 *
 * A territory set is timed on the main thread. The first fully rendered frame after it logs the
 * time from the set and, when the drawing answers a rest, from that rest, to two frames: the first
 * frame of any kind after the set, and that fully rendered one. The first frame is a lower bound:
 * MapLibre parses the GeoJSON on a worker, so the cells may not be in it yet. The fully rendered
 * frame also waits for the basemap's tiles, so the bench measures on-screen times over the grid
 * basemap, which loads none. The rest comes with the drawing, whose follower knows which rest a
 * read served: a rest the padded window already covers is followed by no read, and the next set
 * answers a later change, not it. A rest's read lands once the map is idle, so no frame from
 * before the set is still on its way.
 *
 * The frames line says whether the drawing holds a cell, from its text, not its id: a read of an
 * empty view makes a new drawing with no cell, and its frames belong with the overlay's off ones.
 */
class MapBench(
    private val log: BenchLog,
    private val clock: TimeSource = TimeSource.Monotonic,
) {
    private val frames = FrameStats()

    /** The territory set the next fully rendered frame shows, the rest it answers, and its first frame's times. */
    private var shown: Shown? = null

    /** Whether the territories drawn hold any cell, for the frames line. */
    private var territoryDrawn = false

    /** The display's refresh rate now, and every rate it offers. */
    fun display(
        refreshHz: Float,
        modesHz: List<Float>,
    ) = log.line {
        "display refresh_hz=${benchMs(refreshHz.toDouble())} modes_hz=" +
            modesHz.distinct().sorted().joinToString(",") { benchMs(it.toDouble()) }
    }

    /** One frame MapLibre finished: its times in seconds, as MapLibre gives them, its draw calls and buffer memory. */
    fun frame(
        fully: Boolean,
        encodingS: Double,
        renderingS: Double,
        drawCalls: Int,
        memBuffers: Int,
    ) {
        frames.add((encodingS + renderingS) * MS_PER_S, drawCalls, memBuffers)
        val shown = shown ?: return
        val first = shown.firstFrame ?: shown.elapsed().also { shown.firstFrame = it }
        if (!fully) return
        this.shown = null
        val now = shown.elapsed()
        log.line {
            "rendered set_to_frame_ms=${first.fromSet.benchMs()} set_to_rendered_ms=${now.fromSet.benchMs()}" +
                if (first.fromRest != null && now.fromRest != null) {
                    " rest_to_frame_ms=${first.fromRest.benchMs()} rest_to_rendered_ms=${now.fromRest.benchMs()}"
                } else {
                    ""
                }
        }
    }

    /** The camera went idle: the frames since the last idle. */
    fun idle() = flush("idle")

    /** [block]'s time. */
    fun time(block: () -> Unit): Duration = clock.measureTime(block)

    /**
     * [drawing] was set, its cells in [cells] and its grid in [grid]; [rest] is the drawing's rest,
     * or null when it answers none.
     */
    fun territorySet(
        cells: Duration,
        grid: Duration,
        drawing: TerritoryDrawing,
        rest: TimeMark?,
    ) {
        // A string's equals compares lengths first, so a drawing of many cells costs no scan.
        territoryDrawn = drawing.cells != GeoJson.EMPTY
        shown = Shown(set = clock.markNow(), rest = rest)
        log.line {
            "set set_ms=${(cells + grid).benchMs()} cells_ms=${cells.benchMs()} grid_ms=${grid.benchMs()} " +
                "cells_chars=${drawing.cells.length} grid_chars=${drawing.grid.length}"
        }
    }

    /** The selected cell's outline was set. */
    fun selectedSet(took: Duration) = log.line { "set_selected set_ms=${took.benchMs()}" }

    /** The surface goes: the frames since the last idle. */
    fun released() = flush("released")

    private fun flush(cause: String) {
        val summary = frames.summary() ?: return
        frames.clear()
        val territory = if (territoryDrawn) "drawn" else "none"
        log.line {
            "frames cause=$cause territory=$territory n=${summary.count} p50_ms=${benchMs(summary.p50)} " +
                "p90_ms=${benchMs(summary.p90)} p99_ms=${benchMs(summary.p99)} over_16_7=${summary.over16} " +
                "over_33_3=${summary.over33} max_ms=${benchMs(summary.maxMs)} max_draw_calls=${summary.maxDrawCalls} " +
                "mem_buffers=${summary.memBuffers}"
        }
    }

    private class Shown(
        val set: TimeMark,
        val rest: TimeMark?,
    ) {
        /** The times at the first frame after the set, null until one renders. */
        var firstFrame: Elapsed? = null

        fun elapsed() = Elapsed(fromSet = set.elapsedNow(), fromRest = rest?.elapsedNow())
    }

    private class Elapsed(
        val fromSet: Duration,
        val fromRest: Duration?,
    )

    private companion object {
        const val MS_PER_S = 1000.0
    }
}

/**
 * The upper edges of the frame-time buckets, in milliseconds; the last bucket is open. 16.7 and
 * 33.3 are one and two frames at 60 Hz, so the counts past them are exact.
 */
internal val FRAME_EDGES_MS = doubleArrayOf(4.0, 8.0, 12.0, 16.7, 25.0, 33.3, 50.0, 100.0)

/** One frame at 60 Hz, in milliseconds. */
internal const val FRAME_60_MS = 16.7

/** Two frames at 60 Hz, in milliseconds. */
internal const val FRAMES_60_TWO_MS = 33.3

/**
 * Frame times counted into [FRAME_EDGES_MS]'s buckets: a frame costs a short scan and no
 * allocation, so counting does not skew what it counts.
 */
internal class FrameStats {
    private val counts = IntArray(FRAME_EDGES_MS.size + 1)
    private var total = 0
    private var maxMs = 0.0
    private var maxDrawCalls = 0
    private var memBuffers = 0

    fun add(
        ms: Double,
        drawCalls: Int,
        memBuffers: Int,
    ) {
        counts[bucketOf(ms)]++
        total++
        if (ms > maxMs) maxMs = ms
        if (drawCalls > maxDrawCalls) maxDrawCalls = drawCalls
        this.memBuffers = memBuffers
    }

    /** What the frames since the last [clear] came to, null for none. */
    fun summary(): FrameSummary? {
        if (total == 0) return null
        return FrameSummary(
            count = total,
            p50 = percentile(counts, P50, maxMs),
            p90 = percentile(counts, P90, maxMs),
            p99 = percentile(counts, P99, maxMs),
            over16 = atOrOver(counts, FRAME_60_MS),
            over33 = atOrOver(counts, FRAMES_60_TWO_MS),
            maxMs = maxMs,
            maxDrawCalls = maxDrawCalls,
            memBuffers = memBuffers,
        )
    }

    fun clear() {
        counts.fill(0)
        total = 0
        maxMs = 0.0
        maxDrawCalls = 0
    }

    private companion object {
        const val P50 = 0.5
        const val P90 = 0.9
        const val P99 = 0.99
    }
}

/** The frames since the last idle: their count, percentiles and counts past one and two frames. */
internal data class FrameSummary(
    val count: Int,
    val p50: Double,
    val p90: Double,
    val p99: Double,
    val over16: Int,
    val over33: Int,
    val maxMs: Double,
    val maxDrawCalls: Int,
    val memBuffers: Int,
)

/** The bucket a frame of [ms] falls in: the first whose upper edge lies past it. */
internal fun bucketOf(ms: Double): Int {
    for (i in FRAME_EDGES_MS.indices) {
        if (ms < FRAME_EDGES_MS[i]) return i
    }
    return FRAME_EDGES_MS.size
}

/**
 * The [p] percentile of the frames [counts] holds, as the upper edge of its bucket: a bound, not
 * the frame's own time. The open bucket's edge is [maxMs], and so is any edge past it.
 */
internal fun percentile(
    counts: IntArray,
    p: Double,
    maxMs: Double,
): Double {
    val total = counts.sum()
    if (total == 0) return 0.0
    val rank = ceil(p * total).toInt().coerceIn(1, total)
    var seen = 0
    for (i in counts.indices) {
        seen += counts[i]
        if (seen >= rank) return if (i < FRAME_EDGES_MS.size) minOf(FRAME_EDGES_MS[i], maxMs) else maxMs
    }
    return maxMs
}

/** The frames at [edgeMs] or longer, where [edgeMs] is one of [FRAME_EDGES_MS]. */
internal fun atOrOver(
    counts: IntArray,
    edgeMs: Double,
): Int {
    val first = FRAME_EDGES_MS.indexOfFirst { it == edgeMs } + 1
    require(first > 0) { "not a bucket edge" }
    return (first until counts.size).sumOf { counts[it] }
}
