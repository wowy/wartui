package racing.deadbear.wartui.appcore

import kotlinx.coroutines.flow.StateFlow
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.MapBounds
import racing.deadbear.wartui.core.TerritoryCells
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
     * The Map tab's stored territory cells and tiles in [bounds] at [zoom], tagged with the
     * revision the read began at. Read again once the model's territory revision moves past the
     * answer's, or once its territory state leaves `OFF`: a read sent just after the overlay
     * turns on can arrive before the model shows it on. `Off` means the overlay was off when the
     * read began, and `TooMany` that the view is past the cell cap, with the core's line to show
     * over the map while that view stands. Nothing is drawn for either.
     */
    suspend fun territoryCells(
        bounds: MapBounds,
        zoom: Double,
    ): TerritoryCells

    /** Stop any capture and shut the core down. */
    suspend fun shutdown()
}
