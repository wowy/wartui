package racing.deadbear.wartui.appcore

import racing.deadbear.wartui.core.AppModelNumbered
import racing.deadbear.wartui.core.MapBounds
import racing.deadbear.wartui.core.TerritoryCells
import racing.deadbear.wartui.core.TrailDelta
import racing.deadbear.wartui.core.WartuiIntent

/**
 * The binding's `WartuiApp`, as an interface this project owns. It is the lower of two seams:
 * [ModelRepository] follows its numbered models, and its tests mock it, since the generated
 * class needs the native library to exist at all. [AppCore] is the seam above, for the UI.
 *
 * [send] returns a typed [Sent] where the binding throws `Rejected`: Kotlin declares no checked
 * exceptions, so a mock could not stub the throw.
 */
interface CoreHandle {
    /** The latest model, at once. */
    fun model(): AppModelNumbered

    /** The first model numbered after [after], once there is one, or null once the core has shut down. */
    suspend fun nextModel(after: ULong): AppModelNumbered?

    /** The trail's changes past what the caller holds, once there are some, or null once the core has shut down. */
    suspend fun nextTrail(
        epoch: UInt,
        afterSeq: UInt,
        rev: ULong,
    ): TrailDelta?

    /**
     * The stored territory cells and tiles in [bounds] at [zoom]. Read again once the model's
     * territory revision moves past the answer's, or once its territory state leaves `OFF`.
     * `Off` means the overlay was off when the read began, and `TooMany` that the view is past
     * the cell cap, with the core's line to show over the map while that view stands. Nothing is
     * drawn for either.
     */
    suspend fun territoryCells(
        bounds: MapBounds,
        zoom: Double,
    ): TerritoryCells

    /** Hand the core an [intent]. It returns at once. */
    fun send(intent: WartuiIntent): Sent

    /** Stop any capture and shut the core down. */
    suspend fun shutdown()
}

/** What became of an intent sent. */
enum class Sent {
    /** The core took it. */
    Taken,

    /** The core has shut down, and took nothing. */
    ShutDown,
}
