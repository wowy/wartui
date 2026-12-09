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
 * on the activity's resume, so every start comes while the app is visible, as Android requires.
 */
class CaptureServiceController(
    models: StateFlow<AppModel>,
    permissions: StateFlow<PermissionState>,
    private val starter: ServiceStarter,
    private val notifier: CaptureNotifier,
    scope: CoroutineScope,
) {
    /** The controller's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            var running: Set<ServiceType>? = null
            var notifying: Job? = null
            combine(models.map { it.wants.keepAlive }, permissions.map(::serviceTypes), ::Pair)
                .distinctUntilChanged()
                .collect { (keepAlive, types) ->
                    if (keepAlive && types.isNotEmpty()) {
                        if (types != running) {
                            starter.start(types)
                            running = types
                        }
                        if (notifying == null) notifying = launch { notifier.run() }
                    } else if (running != null) {
                        // The notifier first, so no post follows the service out.
                        notifying?.cancelAndJoin()
                        notifying = null
                        starter.stop()
                        running = null
                    }
                }
        }
}
