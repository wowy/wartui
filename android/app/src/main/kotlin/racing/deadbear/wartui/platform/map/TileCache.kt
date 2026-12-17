package racing.deadbear.wartui.platform.map

/**
 * The street tiles on the phone: the saved streets, which the map kept as it showed them, and the
 * kept streets, which a streets keep fetched. Each records where the phone was or the map looked,
 * so the operator's switch that keeps OpenFreeMap out also deletes them.
 */
interface TileCache {
    /**
     * Stop a running streets keep, then delete every tile, the saved and the kept streets both, and
     * shrink the file they were kept in. One that cannot be deleted, or a clear that does not answer
     * in time, is logged, never thrown.
     */
    suspend fun clear()

    /** The size of the file the tiles are kept in, the kept streets included, in bytes: 0 when no map has kept any. */
    suspend fun bytes(): Long

    /**
     * Keep up to [cacheBytes] of saved streets, beside the kept ones, and add the map's error lines to the phone's log while
     * [errorsLogged]. Setting these never starts the map's engine: they wait for a map or a clear
     * to start it.
     */
    suspend fun configure(
        cacheBytes: Long,
        errorsLogged: Boolean,
    )
}
