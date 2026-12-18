package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.flow.Flow
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.StreetsOrder

/**
 * Runs the streets keep the app core orders: the core plans each keep and words it, and only
 * MapLibre's offline download fills the map's tile database, so the phone fetches.
 */
interface StreetsKeeper {
    /**
     * Run each order [orders] gives, a new one at each id, and stop one that leaves, telling the
     * core through [report]. It returns only when cancelled.
     */
    suspend fun follow(
        orders: Flow<StreetsOrder?>,
        report: (MapIntent) -> Unit,
    )

    /**
     * Read what the phone holds, tell the core while [follow] runs, and set the ambient cache's
     * cap by it. With no tile database it sets MapLibre up for nothing.
     */
    suspend fun refreshHeld()

    /**
     * Delete the kept area whose region is [id], on the operator's confirm, then read what the
     * phone holds as [refreshHeld] does. While a keep runs it deletes nothing.
     */
    suspend fun remove(id: Long)
}
