package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.appcore.benchMs
import racing.deadbear.wartui.core.MapBounds
import racing.deadbear.wartui.core.MapCamera
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.TerritoryBand
import racing.deadbear.wartui.core.TerritoryCells
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TerritoryView
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.WartuiIntent
import java.util.Locale
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.floor
import kotlin.time.TimeMark
import kotlin.time.TimeSource

/**
 * How far a read reaches past the view on each side, as a share of the view's span. Half the view
 * each way makes the window twice the view's size each way, so a pan of up to half a screen, or
 * a following camera moving with each fix, rests inside it and reads nothing. At a quarter, an
 * ordinary pan leaves the window and its new edge stays blank until a read lands
 * (`docs/territory-findings.md` § "The overlay on a phone").
 */
internal const val PAD = 0.5

/** The latitude a window is held to: the map's square projection ends there. */
private const val WINDOW_LAT = 85.05

private const val TURN = 360.0

/**
 * Follows the camera's rests and the model's territory overlay into [drawing], the WDGWars
 * territories the Map tab draws.
 *
 * Rendering is the critical metric, so nothing here runs per frame of a gesture: it acts only on a
 * rest and on a change to the overlay's state, revision or boundaries. Each read asks for a window
 * padded past the view, and a rest inside the window at the same band and revision reads nothing.
 * The core reads on its blocking pool and writes the cells' GeoJSON itself, and the grid's is built
 * on [build], so the main thread only hands the text to the map.
 *
 * A new read cancels the one in flight, and each carries a number: an answer a newer read has
 * overtaken is dropped even when it races its cancellation. While a read runs the drawing already
 * published stays, so the old cells stay on the map until the new ones land.
 *
 * A view past the core's cell cap, padded and bare, draws nothing, and [refused] holds the core's
 * line for it apart from [drawing]: the drawing is what the map parses, compared by id, and a
 * refusal changes only the words over the map. The line stays while a later read runs, as the
 * drawing does, and clears when a read draws, the overlay goes off or the camera rests below the
 * draw boundary.
 *
 * Nothing here logs a place: a camera's and a cell's edges say where the operator looks. A bench
 * build's [bench] takes each read's counts and times on [clock], and an answer's time from the
 * rest it serves. The drawing carries that rest's mark, so the map times its rendered frame from
 * the same rest.
 */
class TerritoryFollower(
    private val core: AppCore,
    private val build: CoroutineDispatcher,
    private val bench: BenchLog = NoBenchLog,
    private val clock: TimeSource = TimeSource.Monotonic,
) {
    private val camera = MutableStateFlow<CameraView?>(null)

    /** The latest rest no read has acted on yet, with when it came. */
    private val rest = AtomicReference<Rest?>(null)
    private val state = MutableStateFlow(TerritoryDrawing.None)

    /** [TerritoryDrawing.None] until the first read lands. */
    val drawing: StateFlow<TerritoryDrawing> = state.asStateFlow()

    private val refusal = MutableStateFlow<TextLine?>(null)

    /** The core's line for the view past the cell cap, while it stands refused; null otherwise. */
    val refused: StateFlow<TextLine?> = refusal.asStateFlow()

    /**
     * The camera came to rest at [view]. The core is told on every rest, the overlay off and
     * zoomed out included: it decides what to fetch from it, and a tap's zoom is read from it.
     */
    fun rested(view: CameraView) {
        val bounds = view.bounds
        val at = MapCamera(south = bounds.south, west = bounds.west, north = bounds.north, east = bounds.east, zoom = view.zoom)
        core.send(WartuiIntent.Map(MapIntent.Camera(at)))
        // A rest at the view already held moves nothing, so nothing acts on it.
        if (view != camera.value) rest.set(Rest(view, clock.markNow()))
        camera.value = view
    }

    /** Follows until cancelled. */
    suspend fun run() {
        coroutineScope {
            val answers = Channel<Answer>(Channel.UNLIMITED)
            val moves =
                combine(camera, core.models.map { it.map.territory.inputs() }.distinctUntilChanged()) { view, inputs ->
                    Moved(view, inputs)
                }
            val following = Following(this, answers)
            // One collector takes both the inputs and the reads' answers, so the follower's state
            // changes in one place, one event at a time.
            merge(moves, answers.receiveAsFlow()).collect(following::on)
        }
    }

    /** The follower's state while [run] runs. Only [on] touches it. */
    private inner class Following(
        private val scope: CoroutineScope,
        private val answers: Channel<Answer>,
    ) {
        /** What the drawing published, or the read in flight, covers. */
        private var target: Target? = null
        private var reading: Job? = null

        /** The number of the latest read: only its answer publishes. */
        private var latest = 0L
        private var ids = 0L
        private var last: Moved? = null

        /** When the rest the latest read serves came, null when it serves none. */
        private var served: TimeMark? = null

        fun on(event: Event) {
            when (event) {
                is Moved -> {
                    last = event
                    // Taken whatever the plan, so a later read for another reason is not timed from it.
                    val rested = rest.getAndUpdate { held -> held?.takeUnless { it.view == event.view } }?.takeIf { it.view == event.view }
                    act(event, rested?.at)
                }

                is Answer.Drawn -> {
                    if (event.seq != latest) return dropped(event)
                    reading = null
                    // The window drawn, which is the bare view when the padded one was past the cap.
                    target = target?.copy(window = event.window, revision = event.revision)
                    val rest = served
                    served = null
                    refusal.value = null
                    state.value =
                        TerritoryDrawing(
                            id = ++ids,
                            cells = event.cells,
                            grid = event.grid,
                            drawZoom = event.inputs.drawZoom,
                            mergeZoom = event.inputs.mergeZoom,
                            closest = event.closest,
                            rest = rest,
                        )
                    val since = rest?.elapsedNow()
                    bench.line {
                        "drawn seq=${event.seq}" + since?.let { " rest_to_drawn_ms=${it.benchMs()}" }.orEmpty()
                    }
                }

                is Answer.Refused -> {
                    if (event.seq != latest) return dropped(event)
                    reading = null
                    served = null
                    bench.line { "refused seq=${event.seq}" }
                    // Only this exact view is known refused: a zoom in from it may fit the cap, and a
                    // rest the window covered while the read ran is read now.
                    target = Target(event.view.bounds.held(), event.band, event.revision, refused = event.view)
                    state.value = TerritoryDrawing.None
                    refusal.value = event.line
                    last?.let { act(it, rested = null) }
                }

                is Answer.Off -> {
                    if (event.seq != latest) return dropped(event)
                    // The overlay was off when the read began: the next input reads again.
                    reading = null
                    served = null
                    bench.line { "off seq=${event.seq}" }
                    target = null
                    state.value = TerritoryDrawing.None
                    refusal.value = null
                }
            }
        }

        /** An answer a newer read overtook. */
        private fun dropped(answer: Answer) = bench.line { "dropped seq=${answer.seq}" }

        /** Acts on [moved], which [rested] brought when it is a rest's, null otherwise. */
        private fun act(
            moved: Moved,
            rested: TimeMark?,
        ) {
            when (val next = plan(target, moved.view, moved.inputs)) {
                Plan.Empty -> {
                    reading?.cancel()
                    reading = null
                    served = null
                    latest++
                    target = null
                    state.value = TerritoryDrawing.None
                    refusal.value = null
                }

                Plan.Keep -> {
                    // A rest the padded window already covers: what the padding saves.
                    if (rested != null) bench.line { "kept" }
                }

                is Plan.Read -> {
                    // A read that overtakes one in flight serves that one's rest when it has none of its own.
                    if (rested != null || reading == null) served = rested
                    reading?.cancel()
                    target = next.target
                    val seq = ++latest
                    reading = scope.launch { answers.send(read(seq, next.target, next.view, moved.inputs)) }
                }
            }
        }
    }

    /**
     * Reads [target]'s window, then the bare view once if the window is past the core's cell cap,
     * and builds the answer's grid on [build]. An answer's revision is its tag, or the model's
     * when the read began if that is later: the model's moving past it is what reads again, and a
     * tag behind a model already seen would read again at once, without end.
     */
    private suspend fun read(
        seq: Long,
        target: Target,
        view: CameraView,
        inputs: TerritoryInputs,
    ): Answer {
        val padded = timedRead(seq, padded = true, target.window, view.zoom)
        val (window, answer) =
            when (padded) {
                is TerritoryCells.TooMany -> {
                    val bare = view.bounds.held()
                    bare to timedRead(seq, padded = false, bare, view.zoom)
                }

                is TerritoryCells.View, TerritoryCells.Off -> {
                    target.window to padded
                }
            }
        return when (answer) {
            is TerritoryCells.View -> {
                val read = answer.v1
                val built = clock.markNow()
                val grid = grid(read)
                val took = built.elapsedNow()
                bench.line {
                    "build seq=$seq build_ms=${took.benchMs()} cells_chars=${read.geojson.length} grid_chars=${grid.length}"
                }
                val closest =
                    when (read.band) {
                        TerritoryBand.CELLS -> true
                        TerritoryBand.MERGED, TerritoryBand.HIDDEN -> false
                    }
                Answer.Drawn(seq, maxOf(read.revision, target.revision), window, read.geojson, grid, closest, inputs)
            }

            is TerritoryCells.TooMany -> {
                Answer.Refused(seq, maxOf(answer.revision, target.revision), target.band, view, answer.line)
            }

            TerritoryCells.Off -> {
                Answer.Off(seq)
            }
        }
    }

    /**
     * One read of [window] from the core, timed for a bench: whether it is [padded], its time and
     * what it holds. `read_ms` spans the whole call, so it takes in the core's read, its GeoJSON
     * text and the binding's copy of that text into a String, which for a wide view runs to
     * megabytes.
     */
    private suspend fun timedRead(
        seq: Long,
        padded: Boolean,
        window: ViewBounds,
        zoom: Double,
    ): TerritoryCells {
        val started = clock.markNow()
        val answer = core.territoryCells(window.mapBounds(), zoom)
        val took = started.elapsedNow()
        bench.line {
            val head = "read seq=$seq padded=$padded read_ms=${took.benchMs()} zoom=${String.format(Locale.ROOT, "%.2f", zoom)}"
            when (answer) {
                is TerritoryCells.View -> {
                    val view = answer.v1
                    "$head answer=view band=${view.band.name} runs=${view.runs} cells=${view.cells} tiles=${view.tiles.size}"
                }

                is TerritoryCells.TooMany -> {
                    "$head answer=too_many"
                }

                TerritoryCells.Off -> {
                    "$head answer=off"
                }
            }
        }
        return answer
    }

    /** In the closest band, the grid over the stored tiles; none in the others, or with nothing stored. */
    private suspend fun grid(view: TerritoryView): String =
        withContext(build) {
            val step = view.step ?: return@withContext GeoJson.EMPTY
            when (view.band) {
                TerritoryBand.CELLS -> GeoJson.lines(territoryGridLines(view.tiles, step))
                TerritoryBand.MERGED, TerritoryBand.HIDDEN -> GeoJson.EMPTY
            }
        }
}

/** What the follower reads by in the model: the rest of it moves without a read. */
internal data class TerritoryInputs(
    val state: TerritoryState,
    val revision: ULong,
    val drawZoom: Double,
    val mergeZoom: Double,
)

internal fun TerritoryModel.inputs() = TerritoryInputs(state, revision, drawZoom, mergeZoom)

/** The band [zoom] falls in, by the model's boundaries: none is written in Kotlin. */
internal fun TerritoryInputs.band(zoom: Double): TerritoryBand =
    when {
        !zoom.isFinite() || zoom < drawZoom -> TerritoryBand.HIDDEN
        zoom < mergeZoom -> TerritoryBand.MERGED
        else -> TerritoryBand.CELLS
    }

/**
 * What a read, in flight or answered, covers: its [window] at [band], read at [revision]. A
 * refusal past the cap covers only the [refused] view itself.
 */
internal data class Target(
    val window: ViewBounds,
    val band: TerritoryBand,
    val revision: ULong,
    val refused: CameraView? = null,
)

internal sealed interface Plan {
    /** Draw nothing, and read nothing. */
    data object Empty : Plan

    /** What is drawn, or on its way, covers the view. */
    data object Keep : Plan

    data class Read(
        val target: Target,
        val view: CameraView,
    ) : Plan
}

/** What the follower does for [view] and [inputs], given what it has read or is reading. */
internal fun plan(
    target: Target?,
    view: CameraView?,
    inputs: TerritoryInputs,
): Plan {
    if (inputs.state == TerritoryState.OFF || view == null) return Plan.Empty
    val band = inputs.band(view.zoom)
    if (band == TerritoryBand.HIDDEN) return Plan.Empty
    if (target != null && target.covers(view, band, inputs.revision)) return Plan.Keep
    return Plan.Read(Target(padded(view.bounds), band, inputs.revision), view)
}

private fun Target.covers(
    view: CameraView,
    band: TerritoryBand,
    revision: ULong,
): Boolean {
    if (this.band != band || this.revision < revision) return false
    return if (refused != null) refused == view else window.contains(view.bounds)
}

/**
 * [view] grown by [PAD] of its span on each side, its latitudes held to the map's and its
 * longitudes unwrapped so east lies east of west, at most a full turn apart.
 */
internal fun padded(view: ViewBounds): ViewBounds {
    val held = view.held()
    val lat = (held.north - held.south) * PAD
    val lng = (held.east - held.west) * PAD
    val west = held.west - lng
    return ViewBounds(
        south = (held.south - lat).coerceAtLeast(-WINDOW_LAT),
        west = west,
        north = (held.north + lat).coerceAtMost(WINDOW_LAT),
        east = minOf(held.east + lng, west + TURN),
    )
}

/**
 * The view with its latitudes held to the map's and its east edge unwrapped past its west: a view
 * across the antimeridian comes with its west edge east of its east edge.
 */
internal fun ViewBounds.held(): ViewBounds {
    val unwrapped = if (east < west) east + TURN else east
    return ViewBounds(
        south = south.coerceIn(-WINDOW_LAT, WINDOW_LAT),
        west = west,
        north = north.coerceIn(-WINDOW_LAT, WINDOW_LAT),
        east = minOf(unwrapped, west + TURN),
    )
}

/** Whether [view] lies inside this window, on whichever world copy the window's longitudes name. */
internal fun ViewBounds.contains(view: ViewBounds): Boolean {
    val inner = view.held()
    if (inner.south < south || inner.north > north) return false
    val turns = floor((inner.west - west) / TURN) * TURN
    return inner.west - turns >= west && inner.east - turns <= east
}

private fun ViewBounds.mapBounds() = MapBounds(south = south, west = west, north = north, east = east)

private sealed interface Event

/** A rest at [view], which came [at]. */
private class Rest(
    val view: CameraView,
    val at: TimeMark,
)

private data class Moved(
    val view: CameraView?,
    val inputs: TerritoryInputs,
) : Event

/** A read's answer, numbered as the read was. */
private sealed interface Answer : Event {
    val seq: Long

    /** The GeoJSON of [window], read at [revision], in the closest band when [closest]. */
    class Drawn(
        override val seq: Long,
        val revision: ULong,
        val window: ViewBounds,
        val cells: String,
        val grid: String,
        val closest: Boolean,
        val inputs: TerritoryInputs,
    ) : Answer

    /** The bare [view] is past the cap too, at [revision]: the core says so in [line]. */
    class Refused(
        override val seq: Long,
        val revision: ULong,
        val band: TerritoryBand,
        val view: CameraView,
        val line: TextLine,
    ) : Answer

    /** The overlay was off when the read began. */
    class Off(
        override val seq: Long,
    ) : Answer
}
