package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/** What [FailedStreets] asks of the map's style. */
internal interface StreetsLayers {
    /** The layers of the basemap's own tile sources, hidden ones too: not the trail's, nor the territories'. */
    fun all(): List<StreetsLayer>

    /** Starts [id]'s layer at [minZoom]. */
    fun startAt(
        id: String,
        minZoom: Float,
    )

    /** Asks the map for one more frame. */
    fun repaint()
}

/** One of the basemap's tile layers: whether the style shows it, and the zoom it starts at. */
internal data class StreetsLayer(
    val id: String,
    val visible: Boolean,
    val minZoom: Float,
)

/**
 * Has the map ask again for the street tiles that failed, once a network returns.
 *
 * MapLibre drops a tile's request with its first answer, an error included, and never asks for that
 * tile again while it stays in view. Only a tile it lets go of is asked for anew. So the streets'
 * layers are hidden for a moment: a source with nothing to draw lets go of its tiles, and as its
 * layers return it takes the loaded ones back from memory and asks for the rest. The streets blink,
 * so this happens only when one of their tiles has failed.
 *
 * A layer is hidden by a start zoom the camera never reaches, not by its visibility. Both leave its
 * source with nothing to draw, but MapLibre lays a source's tiles out again when a layer's visibility
 * changes, which throws away the loaded ones it would otherwise keep in memory.
 *
 * It takes two frames. The first to finish may have been under way before the layers were hidden, so
 * they return after the second. They return after [HIDDEN_WITHIN] whatever the frames do. A map that
 * draws no frame at all, as with the app in the background, has let go of nothing, so it starts over
 * at the next frame it draws.
 *
 * Asking once as a network returns is not enough. A request sent in a dead spot can still be waiting
 * then, and fail only as it times out. And Android can report a network before names resolve on it, so
 * the tiles just asked for fail at once. So for [ASKS_WITHIN] after a return, a failure has the map ask
 * again after a delay, longer each time ([DELAYS]). A view's tiles fail together, so one ask waits at
 * a time, for all of them. Past that a failure waits for the next return: a weak signal on a network
 * that stays would otherwise blink the streets on and on.
 *
 * It is used on the main thread, where MapLibre delivers its events, and its waits run in [scope],
 * which must be that thread's too.
 */
internal class FailedStreets(
    private val layers: StreetsLayers,
    private val scope: CoroutineScope,
) {
    /** Whether a street tile has failed since the map last asked again. */
    private var failed = false

    /** Whether to start over at the next frame, the last try having seen none. */
    private var owed = false

    /** The layers hidden now, null with none. */
    private var hidden: Hidden? = null

    /** Runs for [ASKS_WITHIN] from a network's return, null outside it. */
    private var window: Job? = null

    /** The ask that waits out its delay, null with none, as while the layers are hidden. */
    private var next: Job? = null

    /** The delayed asks since the network returned. */
    private var delayed = 0

    /** A street tile's request failed. */
    fun failed() {
        failed = true
        askLater()
    }

    /** A network returned: asks again for what has failed, and for a while for what fails from here. */
    fun returned() {
        endWindow()
        window =
            scope.launch {
                delay(ASKS_WITHIN)
                window = null
            }
        askAgain()
    }

    /**
     * Has the map ask again for what failed, if anything did. Under way already, it goes on as it is.
     * It leaves the time since a return running, as when the overlay goes off: a request sent before
     * can still fail on the network that returned, and MapLibre drops it whoever says it is online.
     */
    fun askAgain() {
        if (!failed || hidden != null) return
        next?.cancel()
        next = null
        owed = false
        val shown = layers.all().filter { it.visible }
        if (shown.isEmpty()) return
        shown.forEach { layers.startAt(it.id, NEVER_ZOOM.toFloat()) }
        val bound =
            scope.launch {
                delay(HIDDEN_WITHIN)
                expired()
            }
        hidden = Hidden(shown, bound)
    }

    /** The map finished a frame. */
    fun frame() {
        val hidden = hidden
        if (hidden == null) {
            if (owed) askAgain()
            return
        }
        hidden.frames++
        if (hidden.frames < FRAMES) {
            layers.repaint()
            return
        }
        // Every tile that failed is gone with the frame, one whose failure was reported since the hiding too.
        failed = false
        restore(hidden)
    }

    /** The style goes, its layers and tiles with it. */
    fun styleGone() {
        hidden?.bound?.cancel()
        hidden = null
        failed = false
        owed = false
        endWindow()
    }

    /** Asks again after the next delay, if a network returned lately and no ask is to come already. */
    private fun askLater() {
        if (window == null || next != null || hidden != null || owed) return
        val wait = DELAYS[delayed.coerceAtMost(DELAYS.lastIndex)]
        delayed++
        next =
            scope.launch {
                delay(wait)
                next = null
                askAgain()
            }
    }

    private fun endWindow() {
        window?.cancel()
        window = null
        next?.cancel()
        next = null
        delayed = 0
    }

    private fun expired() {
        val hidden = hidden ?: return
        owed = hidden.frames == 0
        restore(hidden)
        // The map may have let go of nothing, so what failed still waits.
        askLater()
    }

    private fun restore(hidden: Hidden) {
        hidden.bound.cancel()
        this.hidden = null
        hidden.layers.forEach { layers.startAt(it.id, it.minZoom) }
    }

    private class Hidden(
        val layers: List<StreetsLayer>,
        val bound: Job,
    ) {
        /** The frames finished since the layers were hidden. */
        var frames = 0
    }

    companion object {
        /** The longest the streets stay hidden, many times what two frames take. */
        val HIDDEN_WITHIN: Duration = 500.milliseconds
        private const val FRAMES = 2

        /**
         * How long after a network's return a failure is asked for again. OkHttp gives a request 10 s
         * to connect and 10 s for each read, so one sent in the dead spot has failed well before the
         * end, and so has a second try at it. An ask still waiting at the end goes ahead.
         */
        val ASKS_WITHIN: Duration = 60.seconds

        /**
         * The delays from a failure to each ask, the last one again after that. The first are short,
         * for a network whose names resolve a moment late. They grow, so a network that never works
         * blinks the streets a few times and not every second.
         */
        val DELAYS: List<Duration> = listOf(1.seconds, 2.seconds, 4.seconds, 8.seconds, 16.seconds)
    }
}
