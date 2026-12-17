package racing.deadbear.wartui.service

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.platform.permissions.PermissionState

/** Starts and stops the capture service, behind an interface so the controller runs in a JVM test. */
interface ServiceStarter {
    /** True once the latest start was refused, as every type it asked for; the next [start] clears it. */
    val refused: StateFlow<Boolean>

    /** Start the service as [types], or restart it as them when it runs. */
    fun start(types: Set<ServiceType>)

    fun stop()
}

/**
 * Keeps the capture service running while the app core wants keeping alive and some service type
 * is permitted, and its notification current. The core wants it through a capture and through an
 * update, and the stage decides the types and the notification's form.
 *
 * It follows the grants as well as the model. Start sends its intent before the location dialog
 * answers, so the model wants keeping alive while the dialog is still up: the service starts, or
 * gains location, once the grant arrives. The gate's state changes only on a request's answer or
 * on the activity's resume, the link's kind only on the operator's connect, and the types follow
 * the stage only where the operator starts a capture or an update, so every start comes while the
 * app is visible, as Android requires. `wants`, the link's kind and the stage are read from one
 * model, so the types never mix two. A stage change that leaves the types as they are restarts
 * nothing.
 *
 * Each start primes the notifier first, so the service's first notification already has the
 * stage's form rather than a placeholder with the wrong tap and actions.
 *
 * A refused service is stopped with its notifier, and not started again as the same types: the
 * same grants would be refused again. It starts again when the permitted types change, or with
 * the next capture or update.
 */
class CaptureServiceController(
    models: StateFlow<AppModel>,
    permissions: StateFlow<PermissionState>,
    private val starter: ServiceStarter,
    private val notifier: ServiceNotifier,
    scope: CoroutineScope,
) {
    // Read and written by [job] alone.
    private var running: Set<ServiceType>? = null
    private var refusedTypes: Set<ServiceType>? = null
    private var notifying: Job? = null

    /** The controller's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            combine(models.map { Triple(it.wants.keepAlive, it.link.kind, it.stage) }, permissions, starter.refused) {
                (keepAlive, link, stage),
                state,
                refused,
                ->
                Triple(keepAlive, serviceTypes(state, link, stage), refused)
            }.distinctUntilChanged()
                .collect { (keepAlive, types, refused) ->
                    if (!keepAlive) {
                        // The next capture or update tries afresh.
                        refusedTypes = null
                        stop()
                        return@collect
                    }
                    if (refused && running != null) {
                        refusedTypes = running
                        stop()
                    }
                    if (types.isEmpty()) {
                        stop()
                    } else if (types != refusedTypes) {
                        if (types != running) {
                            notifier.prime()
                            starter.start(types)
                            running = types
                        }
                        if (notifying == null) notifying = launch { notifier.run() }
                    }
                }
        }

    private suspend fun stop() {
        if (running == null) return
        // The notifier first, so no post follows the service out.
        notifying?.cancelAndJoin()
        notifying = null
        starter.stop()
        running = null
    }
}
