package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds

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
 * It is used on the main thread, where MapLibre delivers its events, and its wait runs in [scope],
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

    /** A street tile's request failed. */
    fun failed() {
        failed = true
    }

    /** Has the map ask again for what failed, if anything did. Under way already, it goes on as it is. */
    fun askAgain() {
        if (!failed || hidden != null) return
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
    }

    private fun expired() {
        val hidden = hidden ?: return
        owed = hidden.frames == 0
        restore(hidden)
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
    }
}
