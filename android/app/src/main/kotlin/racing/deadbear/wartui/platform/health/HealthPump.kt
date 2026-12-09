package racing.deadbear.wartui.platform.health

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Health

/** The binding's `HealthFeed`, which a JVM test cannot construct, as the pump writes to it. */
interface HealthSink {
    fun set(health: Health)
}

/**
 * Reads the phone's health into the app core every ten seconds while a device is connected, so
 * the idle watch and a capture's rows both carry it. With none connected nothing reads it.
 */
class HealthPump(
    private val reader: HealthReader,
    private val sink: HealthSink,
    models: Flow<AppModel>,
    scope: CoroutineScope,
) {
    /** The pump's loop. It ends only when its scope is cancelled. */
    val job: Job =
        scope.launch {
            models
                .map { it.link.kind != null }
                .distinctUntilChanged()
                .collectLatest { connected ->
                    while (connected) {
                        sink.set(reader.read())
                        delay(PERIOD_MS)
                    }
                }
        }

    private companion object {
        const val PERIOD_MS = 10_000L
    }
}
