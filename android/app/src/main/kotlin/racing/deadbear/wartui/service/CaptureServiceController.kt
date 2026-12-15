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
 * is permitted, and its notification current.
 *
 * It follows the grants as well as the model. Start sends its intent before the location dialog
 * answers, so the model wants keeping alive while the dialog is still up: the service starts, or
 * gains location, once the grant arrives. The gate's state changes only on a request's answer or
 * on the activity's resume, and the link's kind only on the operator's connect, so every start
 * comes while the app is visible, as Android requires. `wants` and the link's kind are read from
 * one model, so the types never mix two.
 *
 * A refused service is stopped with its notifier, and not started again as the same types: the
 * same grants would be refused again. It starts again when the permitted types change, or with
 * the next capture.
 */
class CaptureServiceController(
    models: StateFlow<AppModel>,
    permissions: StateFlow<PermissionState>,
    private val starter: ServiceStarter,
    private val notifier: CaptureNotifier,
    scope: CoroutineScope,
) {
    // Read and written by [job] alone.
    private var running: Set<ServiceType>? = null
    private var refusedTypes: Set<ServiceType>? = null
    private var notifying: Job? = null

    /** The controller's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            combine(models.map { it.wants.keepAlive to it.link.kind }, permissions, starter.refused) { (keepAlive, link), state, refused ->
                Triple(keepAlive, serviceTypes(state, link), refused)
            }.distinctUntilChanged()
                .collect { (keepAlive, types, refused) ->
                    if (!keepAlive) {
                        // The next capture tries afresh.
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
