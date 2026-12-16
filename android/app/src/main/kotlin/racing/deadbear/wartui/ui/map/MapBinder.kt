package racing.deadbear.wartui.ui.map

/**
 * Brings a [MapSurface] up to each [MapUiState] with the fewest calls: a map's line source is
 * rebuilt whole on every [MapSurface.setClosed], so the closed list is sent only when it changed.
 *
 * Closed segments never change, so the pair (epoch, the closed list's size) names the list: a
 * reset to a trail of the same length moves the epoch. A surface it has not seen is fresh, and is
 * given the whole state: the camera's last rest, then the latest camera move if it is newer than
 * the rest. A rest on a surface already seen came from that surface, so it calls nothing. The
 * territories are sent only when the drawing's id moves: a map parses their text whole each time.
 * The selected cell is sent only when its outline moves: its count and words are the box's, not the
 * map's.
 */
class MapBinder {
    private var surface: MapSurface? = null
    private var applied: MapUiState? = null

    fun bind(
        state: MapUiState,
        to: MapSurface,
    ) {
        val last = applied.takeIf { surface === to }
        surface = to
        applied = state
        if (state.basemap != null && state.basemap != last?.basemap) to.setBasemap(state.basemap)
        if (last == null || last.epoch != state.epoch || last.closed.size != state.closed.size) to.setClosed(state.closed)
        if (last == null || last.open != state.open) to.setOpen(state.open)
        if (last == null || last.here != state.here) to.setHere(state.here)
        if (last == null || last.territoryDrawing.id != state.territoryDrawing.id) to.setTerritory(state.territoryDrawing)
        if (last == null || last.selected?.outline != state.selected?.outline) to.setSelected(state.selected?.outline)
        if (last == null && state.resting != null) to.restore(state.resting.view)
        val camera = state.camera ?: return
        val moves =
            if (last == null) {
                camera.id > (state.resting?.afterMove ?: 0L)
            } else {
                camera.id != last.camera?.id
            }
        if (moves) to.moveCamera(camera.to)
    }
}
