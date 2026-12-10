package racing.deadbear.wartui.ui.map

/**
 * Brings a [MapSurface] up to each [MapUiState] with the fewest calls: a map's line source is
 * rebuilt whole on every [MapSurface.setClosed], so the closed list is sent only when it changed.
 *
 * Closed segments never change, so the pair (epoch, the closed list's size) names the list: a
 * reset to a trail of the same length moves the epoch. A surface it has not seen is fresh, and is
 * given the whole state, the latest camera move included.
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
        if (state.camera != null && state.camera.id != last?.camera?.id) to.moveCamera(state.camera.to)
    }
}
