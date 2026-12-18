package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.time.Duration

/**
 * Wait until [settled] holds, checking it every [every], for at most [within]. Whether it held.
 *
 * Polled, since what it waits on, MapLibre canceling its requests on its own threads, reports
 * nothing when done.
 */
internal suspend fun awaitSettled(
    settled: () -> Boolean,
    every: Duration,
    within: Duration,
): Boolean =
    withTimeoutOrNull(within) {
        while (!settled()) delay(every)
        true
    } ?: false

/**
 * Whether each call of [snapshot] is canceled or no longer among the calls [now]: a call that
 * finished leaves the dispatcher. A call made after the snapshot does not count.
 */
internal fun <T> snapshotSettled(
    snapshot: List<T>,
    now: Collection<T>,
    isCanceled: (T) -> Boolean,
): Boolean {
    val present = now.toSet()
    return snapshot.all { isCanceled(it) || it !in present }
}
