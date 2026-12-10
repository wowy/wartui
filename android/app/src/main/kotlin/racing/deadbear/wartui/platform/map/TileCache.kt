package racing.deadbear.wartui.platform.map

/**
 * The street tiles the map has kept on the phone. Each records where the map looked, so the
 * operator's switch that keeps OpenFreeMap out also deletes them.
 */
interface TileCache {
    /**
     * Delete every kept tile. One that cannot be deleted, or a clear that does not answer in time,
     * is logged, never thrown.
     */
    suspend fun clear()
}
