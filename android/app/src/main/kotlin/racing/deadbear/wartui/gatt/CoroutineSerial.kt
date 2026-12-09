package racing.deadbear.wartui.gatt

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import racing.deadbear.wartui.appcore.AppLog

/**
 * A [Serial] as one channel, drained by one coroutine in [scope], for as long as [scope] lives.
 *
 * One drain is what keeps the tasks one at a time and in each caller's order, whichever of
 * [dispatcher]'s threads it resumes on. [run] never suspends or blocks, since the binding calls
 * the driver on its own threads and on JNA's. A task's exception is logged and the next task
 * runs: an uncaught one would end the drain, and every task after it would wait forever. An
 * [Error] is not caught: it is a bug, and ends the drain and the app.
 */
class CoroutineSerial(
    private val scope: CoroutineScope,
    private val dispatcher: CoroutineDispatcher,
    private val log: AppLog,
) : Serial {
    private val tasks = Channel<() -> Unit>(Channel.UNLIMITED)

    init {
        scope.launch(dispatcher) {
            try {
                for (task in tasks) {
                    try {
                        task()
                    } catch (e: CancellationException) {
                        // A task is plain code, not a coroutine, so its CancellationException is
                        // a failure like any other. Only the drain's own cancellation ends it.
                        ensureActive()
                        failed(e)
                    } catch (e: Exception) {
                        failed(e)
                    }
                }
            } finally {
                // A task posted after the scope ends fails to send, and is logged, rather than
                // waiting in a queue nothing drains.
                tasks.close()
            }
        }
    }

    override fun run(task: () -> Unit) = post(task)

    override fun later(
        ms: Long,
        task: () -> Unit,
    ) {
        scope.launch(dispatcher) {
            delay(ms)
            post(task)
        }
    }

    private fun post(task: () -> Unit) {
        if (tasks.trySend(task).isFailure) log.warn("a radio task came after the radio's queue ended")
    }

    private fun failed(e: Exception) {
        log.warn("a radio task failed: ${e.stackTraceToString()}")
    }
}
