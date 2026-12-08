package racing.deadbear.wartui.appcore

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import racing.deadbear.wartui.core.AppModel

/**
 * The core's numbered models as a [StateFlow]. It starts from the model the core holds, then
 * asks for the one after the last it saw, on [dispatcher] in [scope], until the core shuts down.
 * A model the core published while it was not asking is skipped, not queued: only the latest is
 * ever drawn.
 */
class ModelRepository(
    handle: CoreHandle,
    scope: CoroutineScope,
    dispatcher: CoroutineDispatcher,
) {
    private val first = handle.model()
    private val state = MutableStateFlow(first.value)

    val models: StateFlow<AppModel> = state.asStateFlow()

    /** The loop that follows the models. It completes once the core has shut down. */
    val job: Job =
        scope.launch(dispatcher) {
            var lastSeq = first.seq
            while (true) {
                val next = handle.nextModel(lastSeq) ?: break
                lastSeq = next.seq
                state.value = next.value
            }
        }
}
