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
 * main thread: MapLibre posts its renderer's frame and tile events to the map's loop there, in the
 * order the renderer made them, so the state needs no lock.
 *
 * MapLibre renders on its own GL thread, which `dumpsys gfxinfo` does not see, so each frame's
 * time is MapLibre's own: its encoding and rendering time on the CPU, without the GPU's work or
 * the wait for vsync. Each frame goes into [FrameStats], and each camera idle logs the frames
 * since the last one. Nothing else runs per frame.
 *
 * The `arrived` line is the time to screen of the territories' tiles: from a jump or an idle to the
 * first frame after the last of them has parsed. No event says a view's last tile has parsed, so the
 * line stays open through a quiet gap and is logged once the camera moves again. A tile answered
 * empty may never parse, and is then not in it.
 *
 * A new source for the territories starts the count of tiles again ([territories]): while a new
 * revision loads under the one drawn, the tiles counted are the new one's. The line's times then
 * run from the camera's rest to the new revision on screen, the fetch between them included.
 *
 * The frames line says whether the territories were on the map, held cells in view or not.
 */
class MapBench(
    private val log: BenchLog,
    private val clock: TimeSource = TimeSource.Monotonic,
) {
    private val frames = FrameStats()

    /** Whether the territories are on the map, for the frames line. */
    private var territoryDrawn = false

    /** The tiles since the last jump or idle, null before the first and while the camera moves by hand. */
    private var arrival: Arrival? = null
    private var jumps = 0L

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
        encodingS: Double,
        renderingS: Double,
        drawCalls: Int,
        memBuffers: Int,
    ) {
        val ms = (encodingS + renderingS) * MS_PER_S
        frames.add(ms, drawCalls, memBuffers)
        arrival?.frame(ms)
    }

    /** One of the territories' tiles moved on, of the newest source alone. */
    internal fun tile(
        step: TileStep,
        tile: TileId,
    ) {
        arrival?.tile(step, tile)
    }

    /** The territories draw from a new source, or from none when they are not [drawn]. */
    fun territories(drawn: Boolean) {
        territoryDrawn = drawn
        arrival?.restart()
    }

    /** A jump is about to be applied. The answer names it to [jumped]. */
    fun jumping(): Long {
        arrived()
        arrival = Arrival(clock.markNow(), jump = ++jumps)
        return jumps
    }

    /**
     * Every camera event jump [id] made has been delivered. Until then each one is taken for the
     * jump's own: a jump that interrupts a move brings that move's idle before its own start.
     */
    fun jumped(id: Long) {
        arrival?.let { if (it.jump == id) it.delivered = true }
    }

    /** The camera started to move. */
    fun moveStarted() {
        if (arrival?.awaitsRest() == true) return
        arrived()
    }

    /** The camera went idle: the frames since the last idle, and the jump's rest or a new arrival. */
    fun idle() {
        flush("idle")
        val open = arrival
        if (open != null && open.awaitsRest()) {
            open.rest = open.start.elapsedNow()
            return
        }
        arrived()
        arrival = Arrival(clock.markNow(), jump = null).also { it.rest = Duration.ZERO }
    }

    /** Closes the arrival open and logs it. */
    private fun arrived() {
        val open = arrival ?: return
        arrival = null
        log.line { "arrived ${open.summary()}" }
    }

    /** [block]'s time. */
    fun time(block: () -> Unit): Duration = clock.measureTime(block)

    /** The selected cell's outline was set. */
    fun selectedSet(took: Duration) = log.line { "set_selected set_ms=${took.benchMs()}" }

    /** The surface goes: the frames since the last idle, and the arrival open. */
    fun released() {
        flush("released")
        arrived()
    }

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

    /** The tiles parsed since [start], a jump numbered [jump] or, with null, an idle. Its times are from [start]. */
    private class Arrival(
        val start: TimeMark,
        val jump: Long?,
    ) {
        /** Whether MapLibre has delivered every camera event of the jump's own. */
        var delivered = false

        /** When the camera came to rest. */
        var rest: Duration? = null
        private val outstanding = mutableSetOf<TileId>()
        private var tiles = 0

        /** When the last parse ended, and the first frame since. */
        private var parsedAt: Duration? = null
        private var shownAt: Duration? = null
        private var maxFrameMs = 0.0
        private var over33 = 0

        /** [maxFrameMs] and [over33] as they were at [shownAt], so frames past it are left out. */
        private var maxAtShown = 0.0
        private var over33AtShown = 0

        /** Whether a move start or an idle is still the jump's own. */
        fun awaitsRest() = jump != null && (!delivered || rest == null)

        /** Counts tiles from here: those so far are of a source no longer the newest. */
        fun restart() {
            outstanding.clear()
            tiles = 0
            parsedAt = null
            shownAt = null
        }

        fun tile(
            step: TileStep,
            tile: TileId,
        ) {
            when (step) {
                // Its parse starts the count: an arrival times what reaches the map.
                TileStep.Requested -> {
                    return
                }

                TileStep.ParseStarted -> {
                    outstanding += tile
                }

                TileStep.ParseEnded -> {
                    // An end with no start belongs to a parse from before this arrival.
                    if (!outstanding.remove(tile)) return
                    tiles++
                    parsedAt = start.elapsedNow()
                    shownAt = null
                }

                TileStep.Failed, TileStep.Canceled -> {
                    outstanding.remove(tile)
                }
            }
        }

        fun frame(ms: Double) {
            if (ms > maxFrameMs) maxFrameMs = ms
            if (ms >= FRAMES_60_TWO_MS) over33++
            if (parsedAt == null || shownAt != null) return
            shownAt = start.elapsedNow()
            maxAtShown = maxFrameMs
            over33AtShown = over33
        }

        fun summary(): String {
            val parsed = parsedAt ?: return "none" + if (outstanding.isEmpty()) "" else " unfinished"
            val shown = shownAt
            val rest = rest
            return listOfNotNull(
                if (jump != null) "jump_to_parsed_ms=${parsed.benchMs()}" else null,
                if (jump != null && shown != null) "jump_to_shown_ms=${shown.benchMs()}" else null,
                if (rest != null && shown != null) "rest_to_shown_ms=${(shown - rest).benchMs()}" else null,
                "tiles=$tiles",
                "max_frame_ms=${benchMs(if (shown != null) maxAtShown else maxFrameMs)}",
                "over_33_3=${if (shown != null) over33AtShown else over33}",
                // A parse no frame has shown yet is as unfinished as one still running.
                if (outstanding.isNotEmpty() || shown == null) "unfinished" else null,
            ).joinToString(" ")
        }
    }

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
