package racing.deadbear.wartui.appcore

import kotlinx.coroutines.flow.StateFlow
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.TrailDelta
import racing.deadbear.wartui.core.WartuiIntent

/**
 * The app core as the rest of the app sees it: the latest model, and the operator's intents.
 *
 * It is one of two seams over the binding. This one is what a ViewModel holds and its tests mock:
 * a model already turned into a `StateFlow`, and a `send` that never throws at a composable.
 * [CoreHandle], beneath it, is shaped as the binding is, so the loop that follows the models is
 * tested against it without the native library.
 */
interface AppCore {
    /** The latest model. It holds the last one when the core shuts down. */
    val models: StateFlow<AppModel>

    /** Send the operator's [intent]. One the core rejects is logged, never thrown. */
    fun send(intent: WartuiIntent)

    /**
     * What changed in the Map tab's trail since what the caller holds: the last delta's [epoch] and
     * [rev], and the last closed [afterSeq]. Null once the core has shut down.
     */
    suspend fun nextTrail(
        epoch: UInt,
        afterSeq: UInt,
        rev: ULong,
    ): TrailDelta?

    /**
     * The territory overlay's web-mercator tile [z]/[x]/[y], as a Mapbox Vector Tile. Empty when
     * there is nothing to draw there, the overlay off included, and null when the read failed. It
     * blocks on the read and may run on several threads at once: never on the main thread. A tile
     * names no revision, so ask again for each once the model's territory revision moves, or its
     * state leaves `OFF`.
     */
    fun territoryTile(
        z: UByte,
        x: UInt,
        y: UInt,
    ): ByteArray?

    /** Stop any capture and shut the core down. */
    suspend fun shutdown()
}
