package racing.deadbear.wartui.ui.map

import androidx.compose.ui.graphics.toArgb
import org.maplibre.android.maps.Style
import org.maplibre.android.style.expressions.Expression
import org.maplibre.android.style.layers.FillLayer
import org.maplibre.android.style.layers.Layer
import org.maplibre.android.style.layers.LineLayer
import org.maplibre.android.style.layers.PropertyFactory
import org.maplibre.android.style.layers.PropertyValue
import org.maplibre.android.style.layers.TransitionOptions
import org.maplibre.android.style.sources.TileSet
import org.maplibre.android.style.sources.VectorSource
import racing.deadbear.wartui.ui.theme.WartuiColors

/**
 * The territories' sources and layers on MapLibre: the gray grid, then each cell's fill, then its
 * outline, both in its gang's color, as the site draws them. The outline and the grid start at the
 * core's merge zoom: further out a cell is a dot or two across. All go under the layer [above].
 *
 * [TerritorySwap] orders the calls. Each source's tiles come from [TerritoryCalls].
 */
internal class MapLibreTerritories(
    private val colors: WartuiColors,
    private val above: String,
) : TerritoryLayers {
    /** The style drawn on, null while none is loaded. */
    var style: Style? = null

    override fun show(
        source: Int,
        tiles: TerritoryTiles,
    ) = add(source, tiles, below = above, drawn = true)

    override fun load(
        source: Int,
        tiles: TerritoryTiles,
        under: Int,
    ) = add(source, tiles, below = layerId(under, Part.entries.first()), drawn = false)

    /**
     * MapLibre's renderer may take the style between two of these calls, so each layer's change
     * comes in a pair: at worst one frame draws one of the three layers twice, and none lacks it.
     */
    override fun swap(
        from: Int,
        to: Int,
    ) {
        val style = style ?: return
        for (part in Part.entries) {
            style.getLayer(layerId(to, part))?.setProperties(opacity(part, part.opacity))
            style.removeLayer(layerId(from, part))
        }
        style.removeSource(sourceId(from))
    }

    override fun remove(source: Int) {
        val style = style ?: return
        // MapLibre keeps a source that a layer still draws from.
        for (part in Part.entries) style.removeLayer(layerId(source, part))
        style.removeSource(sourceId(source))
    }

    private fun add(
        source: Int,
        tiles: TerritoryTiles,
        below: String,
        drawn: Boolean,
    ) {
        val style = style ?: return
        style.addSource(vectorSource(source, tiles))
        for (part in Part.entries) {
            val layer = layer(part, source, tiles)
            layer.setProperties(opacity(part, if (drawn) part.opacity else UNSEEN))
            style.addLayerBelow(layer, below)
        }
    }

    /**
     * No tile goes into MapLibre's cache database: a volatile source's tiles stay out of it, and the
     * core reads one faster than that cache would. By default MapLibre also loads the tiles four
     * zooms out, to have something to show on a zoom out. Those hold the most cells of all, so none
     * is asked for.
     */
    private fun vectorSource(
        source: Int,
        tiles: TerritoryTiles,
    ) = VectorSource(
        sourceId(source),
        TileSet(TILE_JSON, territoryTileUrl(tiles.revision)).apply {
            setMinZoom(tiles.drawZoom.toFloat())
            setMaxZoom(tiles.tileMaxZoom.toFloat())
        },
    ).apply {
        setVolatile(true)
        prefetchZoomDelta = 0
    }

    /**
     * A change of opacity takes effect at once: MapLibre fades one over 300 ms by default, so a swap
     * would dim the territories and bring them back.
     */
    private fun layer(
        part: Part,
        source: Int,
        tiles: TerritoryTiles,
    ): Layer {
        val id = layerId(source, part)
        val from = sourceId(source)
        val color = Expression.toColor(Expression.get(COLOR))
        return when (part) {
            Part.Grid -> {
                LineLayer(id, from).apply {
                    setSourceLayer(GRID_LAYER)
                    setProperties(PropertyFactory.lineColor(colors.hint.toArgb()), PropertyFactory.lineWidth(GRID_WIDTH))
                    lineOpacityTransition = AT_ONCE
                    minZoom = tiles.mergeZoom.toFloat()
                }
            }

            Part.Fill -> {
                FillLayer(id, from).apply {
                    setSourceLayer(CELLS_LAYER)
                    setProperties(PropertyFactory.fillColor(color))
                    fillOpacityTransition = AT_ONCE
                    minZoom = tiles.drawZoom.toFloat()
                }
            }

            Part.Outline -> {
                LineLayer(id, from).apply {
                    setSourceLayer(CELLS_LAYER)
                    setProperties(PropertyFactory.lineColor(color), PropertyFactory.lineWidth(CELL_LINE_WIDTH))
                    lineOpacityTransition = AT_ONCE
                    minZoom = tiles.mergeZoom.toFloat()
                }
            }
        }
    }

    private fun opacity(
        part: Part,
        value: Float,
    ): PropertyValue<Float> =
        when (part) {
            Part.Fill -> PropertyFactory.fillOpacity(value)
            Part.Grid, Part.Outline -> PropertyFactory.lineOpacity(value)
        }

    /** The layers of one source, lowest first, each with the opacity it is drawn at. */
    private enum class Part(
        val key: String,
        val opacity: Float,
    ) {
        Grid("grid", 0.5f),

        /** This and the outline's are the site's own, for another gang's cell. */
        Fill("fill", 0.58f),
        Outline("outline", 0.55f),
    }

    companion object {
        private const val SOURCE = "wartui-territory-tiles-"

        /** The TileJSON version a [TileSet] states. */
        private const val TILE_JSON = "2.2.0"

        // The core's names for a tile's layers and the property that holds a cell's color, as `#rrggbb`.
        private const val CELLS_LAYER = "cells"
        private const val GRID_LAYER = "grid"
        private const val COLOR = "color"

        private const val CELL_LINE_WIDTH = 0.7f
        private const val GRID_WIDTH = 0.5f

        /**
         * A loading source's opacity: under half a step of an 8-bit color, so nothing shows. At
         * zero MapLibre skips the layer, and never loads the tiles of a source no layer draws.
         */
        private const val UNSEEN = 0.001f
        private val AT_ONCE = TransitionOptions(0, 0)

        private fun sourceId(source: Int) = SOURCE + source

        private fun layerId(
            source: Int,
            part: Part,
        ) = "$SOURCE$source-${part.key}"

        /** The number of the territories' source [id] names, null for any other source. */
        fun sourceOf(id: String): Int? = if (id.startsWith(SOURCE)) id.substring(SOURCE.length).toIntOrNull() else null
    }
}
