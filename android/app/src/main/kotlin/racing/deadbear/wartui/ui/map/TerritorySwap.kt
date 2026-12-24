package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds

/**
 * What [TerritorySwap] asks of the map's style. Each source it names is a number of its own, never
 * used again, so a late event of a source since removed is not taken for another's.
 */
internal interface TerritoryLayers {
    /** Adds [tiles] as [source], drawn at once. */
    fun show(
        source: Int,
        tiles: TerritoryTiles,
    )

    /** Adds [tiles] as [source] under [under]'s layers, too faint to see, so the map loads its tiles. */
    fun load(
        source: Int,
        tiles: TerritoryTiles,
        under: Int,
    )

    /** Draws [to], which [load] added, and removes [from]. */
    fun swap(
        from: Int,
        to: Int,
    )

    /** Removes [source]'s layers, then the source, which frees its tiles' memory. */
    fun remove(source: Int)
}

/**
 * Puts each revision of the WDGWars territories on the map without a blank or a flash.
 *
 * A MapLibre vector source cannot change its URL, so a new revision is a new source, whose tiles
 * take a moment to load. The one drawn stays until they have, then the two trade places. While one
 * waits, a newer revision takes its place: a save for offline commits many regions in a row, and
 * only the last is worth loading. The first source has nothing to replace and is drawn at once.
 *
 * It swaps on the first frame that finds the new source's tiles read ([TilesRead]), or after
 * [SWAP_WITHIN] if none does: a view the territories have no tile for asks for none, and nothing
 * then says it is ready. A frame, and not the last tile's event alone, because the tile reaches the
 * renderer on its own thread.
 *
 * Loading a style drops every source with it. The next style draws the latest revision alone.
 *
 * It is used on the main thread, where MapLibre delivers its events, and its wait runs in [scope],
 * which must be that thread's too.
 */
internal class TerritorySwap(
    private val layers: TerritoryLayers,
    private val scope: CoroutineScope,
) {
    private var latest: TerritoryTiles? = null
    private var styled = false
    private var sources = 0

    /** The source drawn, null with none. */
    private var shown: Int? = null

    /** The source loading to replace [shown], null with none. */
    private var waiting: Waiting? = null

    /** The source of the latest revision given, loading or drawn; null with none. */
    val newest: Int?
        get() = waiting?.source ?: shown

    /** The territories to draw, null for none. */
    fun set(tiles: TerritoryTiles?) {
        if (tiles == latest) return
        latest = tiles
        if (styled) draw()
    }

    /** A style has loaded, with none of the territories' sources in it. */
    fun styleLoaded() {
        styled = true
        draw()
    }

    /** The style goes, and every source with it. */
    fun styleGone() {
        styled = false
        shown = null
        waiting?.timeout?.cancel()
        waiting = null
    }

    /** One of [source]'s tiles moved on. */
    fun tile(
        source: Int,
        step: TileStep,
        tile: TileId,
    ) {
        val waiting = waiting ?: return
        if (waiting.source == source) waiting.read.on(step, tile)
    }

    /** The map finished a frame, [fully] when it had nothing left to load for it. */
    fun frame(fully: Boolean) {
        val waiting = waiting ?: return
        if (waiting.read.done(fully)) swap()
    }

    private fun draw() {
        waiting?.let {
            it.timeout.cancel()
            layers.remove(it.source)
        }
        waiting = null
        val tiles = latest
        val old = shown
        when {
            tiles == null -> {
                old?.let(layers::remove)
                shown = null
            }

            old == null -> {
                val source = ++sources
                layers.show(source, tiles)
                shown = source
            }

            else -> {
                val source = ++sources
                layers.load(source, tiles, under = old)
                val timeout =
                    scope.launch {
                        delay(SWAP_WITHIN)
                        swap()
                    }
                waiting = Waiting(source, timeout)
            }
        }
    }

    private fun swap() {
        val next = waiting ?: return
        val old = shown ?: return
        next.timeout.cancel()
        waiting = null
        shown = next.source
        layers.swap(from = old, to = next.source)
    }

    private class Waiting(
        val source: Int,
        val timeout: Job,
    ) {
        val read = TilesRead()
    }

    companion object {
        /** The longest a new revision waits for its tiles, many times what a tablet's view takes. */
        val SWAP_WITHIN: Duration = 2.seconds
    }
}

/**
 * Whether a source's tiles in view are all read, from MapLibre's events for them.
 *
 * MapLibre asks for every tile of a view in one pass, before any of them parses. So once none it
 * asked for is still to parse, the view is whole. Parse events alone would not say so: MapLibre may
 * parse a view's tiles one after another, with none under way in between.
 *
 * A tile answered empty may never parse. Then a fully rendered frame says it: MapLibre counts a
 * frame so once every tile of every source is read. The streets' are among them, so on a slow
 * network it is the later of the two.
 *
 * A failed tile is as done as a parsed one: MapLibre drops a tile's request with its first answer, so
 * no other comes while the tile stays in view. [TerritoryCalls] has read it twice by then.
 */
private class TilesRead {
    private val unread = mutableSetOf<TileId>()

    /** Whether any event came: a frame from before the source was added is no sign of it. */
    private var heard = false
    private var requested = false

    fun on(
        step: TileStep,
        tile: TileId,
    ) {
        heard = true
        when (step) {
            TileStep.Requested -> {
                requested = true
                unread += tile
            }

            TileStep.ParseStarted -> {
                unread += tile
            }

            TileStep.ParseEnded, TileStep.Failed, TileStep.Canceled -> {
                unread -= tile
            }
        }
    }

    fun done(fully: Boolean): Boolean = (requested && unread.isEmpty()) || (heard && fully)
}

/** A step of a tile's way onto the map, of those MapLibre reports. */
internal enum class TileStep {
    Requested,
    ParseStarted,
    ParseEnded,

    /** Its request failed, and MapLibre does not ask again while it stays in view. */
    Failed,

    /** It is no longer wanted, as when it left the view. */
    Canceled,
}

/**
 * A tile of the territories' source, by its place in MapLibre's pyramid. It names a place on the
 * map, so it is a key alone and never reaches a line.
 */
internal data class TileId(
    val x: Int,
    val y: Int,
    val z: Int,
    val wrap: Int,
    val overscaledZ: Int,
)
