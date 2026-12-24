package racing.deadbear.wartui.appcore

import racing.deadbear.wartui.core.AppModelNumbered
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
