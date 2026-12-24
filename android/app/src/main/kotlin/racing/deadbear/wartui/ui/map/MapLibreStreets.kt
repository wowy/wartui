package racing.deadbear.wartui.ui.map

import org.maplibre.android.maps.MapLibreMap
import org.maplibre.android.maps.Style
import org.maplibre.android.style.layers.CircleLayer
import org.maplibre.android.style.layers.FillExtrusionLayer
import org.maplibre.android.style.layers.FillLayer
import org.maplibre.android.style.layers.HeatmapLayer
import org.maplibre.android.style.layers.Layer
import org.maplibre.android.style.layers.LineLayer
import org.maplibre.android.style.layers.Property
import org.maplibre.android.style.layers.RasterLayer
import org.maplibre.android.style.layers.SymbolLayer
import org.maplibre.android.style.sources.RasterSource
import org.maplibre.android.style.sources.VectorSource

/**
 * The basemap's own tile layers on MapLibre: every layer of a vector or raster source that is not
 * the territories'. The trail, "here" and the selected cell draw from GeoJSON, so none is among them.
 * [FailedStreets] orders the calls.
 */
internal class MapLibreStreets : StreetsLayers {
    /** The map and the style drawn on it, null while none is loaded. */
    private var drawn: Drawn? = null

    fun styleLoaded(
        map: MapLibreMap,
        style: Style,
    ) {
        drawn = Drawn(map, style)
    }

    fun styleGone() {
        drawn = null
    }

    override fun all(): List<StreetsLayer> {
        val style = drawn?.style ?: return emptyList()
        val sources =
            style.sources
                .filter { it is VectorSource || it is RasterSource }
                .map { it.id }
                .filter { MapLibreTerritories.sourceOf(it) == null }
                .toSet()
        return style.layers
            .filter { sourceId(it) in sources }
            .map { StreetsLayer(it.id, visible = it.visibility.value != Property.NONE, minZoom = it.minZoom) }
    }

    override fun startAt(
        id: String,
        minZoom: Float,
    ) {
        drawn?.style?.getLayer(id)?.minZoom = minZoom
    }

    override fun repaint() {
        drawn?.map?.triggerRepaint()
    }

    /** The source [layer] draws from, null for one with none. MapLibre has no such call on every layer. */
    private fun sourceId(layer: Layer): String? =
        when (layer) {
            is CircleLayer -> layer.sourceId
            is FillExtrusionLayer -> layer.sourceId
            is FillLayer -> layer.sourceId
            is HeatmapLayer -> layer.sourceId
            is LineLayer -> layer.sourceId
            is RasterLayer -> layer.sourceId
            is SymbolLayer -> layer.sourceId
            else -> null
        }

    private class Drawn(
        val map: MapLibreMap,
        val style: Style,
    )
}
