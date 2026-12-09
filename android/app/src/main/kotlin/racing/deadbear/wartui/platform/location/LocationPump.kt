package racing.deadbear.wartui.platform.location

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.FeedLoss
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState

/**
 * Feeds the phone's fixes to the app core while it wants them and the operator has granted
 * precise location, and tells it why fixes stopped.
 *
 * It runs the [source] only while the model wants location and the gate reads it granted, so the
 * provider is off whenever no stage needs it. It never asks for the permission: that waits for
 * an operator's action (`LocationPrompter`). While the gate reads not asked it reports nothing,
 * since the operator has refused nothing yet. An approximate-only grant reads denied at the gate,
 * since its fixes would all be refused as coarse, and is reported as its own loss: the operator
 * granted location, only not precise.
 *
 * Each loss is reported once as the pump moves into it, not on every model: the feed holds it
 * until the next fix.
 */
class LocationPump(
    private val source: LocationSource,
    private val sink: LocationSink,
    permissions: StateFlow<PermissionState>,
    models: Flow<AppModel>,
    private val wallNow: () -> Long,
    private val elapsedNow: () -> Long,
    scope: CoroutineScope,
) {
    /** The pump's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            combine(models, permissions) { model, state -> plan(model.wants.location, state) }
                .distinctUntilChanged()
                .collectLatest { plan ->
                    when (plan) {
                        Plan.Rest -> Unit
                        Plan.Refused -> sink.lost(FeedLoss.DENIED)
                        Plan.Approximate -> sink.lost(FeedLoss.APPROXIMATE)
                        Plan.Run -> run()
                    }
                }
        }

    /** Feed fixes until cancelled, which stops the source's updates. */
    private suspend fun run() {
        if (!source.hasProvider) {
            sink.lost(FeedLoss.UNAVAILABLE)
            return
        }
        var enabled: Boolean? = null
        source.updates().collect { event ->
            when (event) {
                is SourceEvent.Fix -> {
                    sink.push(fixOf(event.fix, wallNow(), elapsedNow()))
                }

                is SourceEvent.Provider -> {
                    if (!event.enabled && enabled != false) sink.lost(FeedLoss.DISABLED)
                    enabled = event.enabled
                }
            }
        }
    }
}

private enum class Plan {
    /** Nothing wanted, or nothing refused yet: the provider stays off and nothing is said. */
    Rest,

    /** Wanted, and the operator refused location. */
    Refused,

    /** Wanted, and the operator granted approximate location but not precise. */
    Approximate,

    /** Wanted, and granted. */
    Run,
}

private fun plan(
    wanted: Boolean,
    state: PermissionState,
): Plan =
    if (!wanted) {
        Plan.Rest
    } else {
        when (state.location) {
            Grant.Granted -> Plan.Run
            Grant.NotAsked -> Plan.Rest
            Grant.Denied, Grant.DeniedForGood -> if (state.approximate) Plan.Approximate else Plan.Refused
        }
    }
