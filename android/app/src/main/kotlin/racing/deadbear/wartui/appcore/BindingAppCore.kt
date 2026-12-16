package racing.deadbear.wartui.appcore

import kotlinx.coroutines.flow.StateFlow
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.MapBounds
import racing.deadbear.wartui.core.TerritoryCells
import racing.deadbear.wartui.core.TrailDelta
import racing.deadbear.wartui.core.WartuiIntent

/**
 * [AppCore] over a [CoreHandle], its models from [repository].
 *
 * A rejected intent is logged by its class alone. An intent's own text can be an API key (the
 * Settings tab's), and no key reaches a log (AGENTS.md § "Invariants that are easy to break").
 */
class BindingAppCore(
    private val handle: CoreHandle,
    repository: ModelRepository,
    private val log: AppLog,
) : AppCore {
    override val models: StateFlow<AppModel> = repository.models

    override fun send(intent: WartuiIntent) {
        when (handle.send(intent)) {
            Sent.Taken -> Unit
            Sent.ShutDown -> log.warn("rejected ${intent::class.simpleName}")
        }
    }

    override suspend fun nextTrail(
        epoch: UInt,
        afterSeq: UInt,
        rev: ULong,
    ): TrailDelta? = handle.nextTrail(epoch, afterSeq, rev)

    override suspend fun territoryCells(
        bounds: MapBounds,
        zoom: Double,
    ): TerritoryCells = handle.territoryCells(bounds, zoom)

    override suspend fun shutdown() = handle.shutdown()
}
