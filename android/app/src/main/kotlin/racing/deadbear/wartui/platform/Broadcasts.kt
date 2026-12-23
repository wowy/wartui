package racing.deadbear.wartui.platform

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import androidx.core.content.ContextCompat
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow

/**
 * [read] of each broadcast matching [filter] while collected, after [first] when given, and
 * after the last sticky one, which registering returns, or [noSticky] when given and there is
 * none.
 *
 * The receiver is not exported unless [exported]: the system still reaches it, and no other app
 * can. Android does not replay a sticky broadcast to such a receiver as it registers, so the
 * registration's own answer gives the current value.
 */
internal fun <T> Context.broadcasts(
    filter: IntentFilter,
    first: (() -> T)? = null,
    noSticky: (() -> T)? = null,
    exported: Boolean = false,
    read: (Intent) -> T,
): Flow<T> =
    callbackFlow {
        val receiver =
            object : BroadcastReceiver() {
                override fun onReceive(
                    context: Context,
                    intent: Intent,
                ) {
                    trySend(read(intent))
                }
            }
        first?.let { trySend(it()) }
        val flags = if (exported) ContextCompat.RECEIVER_EXPORTED else ContextCompat.RECEIVER_NOT_EXPORTED
        val sticky = ContextCompat.registerReceiver(this@broadcasts, receiver, filter, flags)
        when {
            sticky != null -> trySend(read(sticky))
            noSticky != null -> trySend(noSticky())
        }
        awaitClose { unregisterReceiver(receiver) }
    }
