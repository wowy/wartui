package racing.deadbear.wartui.platform.permissions

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext

/**
 * [PermissionPlatform] on Android. The system's request needs an activity's result launcher, so
 * the activity attaches itself in `onCreate` and detaches in `onDestroy`.
 *
 * The answer waits here, not in the activity. An activity recreated while the system's dialog is
 * up registers a launcher of its own, and the system delivers the answer to that one, which
 * completes the same wait.
 */
class AndroidPermissionPlatform(
    private val context: Context,
    private val main: CoroutineDispatcher,
) : PermissionPlatform {
    @Volatile
    private var activity: ComponentActivity? = null

    /** Read and written on [main] alone, as are [pending]. */
    private var launcher: ActivityResultLauncher<Array<String>>? = null
    private var pending: CompletableDeferred<Boolean>? = null

    override val apiLevel: Int get() = Build.VERSION.SDK_INT

    fun attach(activity: ComponentActivity) {
        this.activity = activity
        launcher =
            activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { answers ->
                // A dismissed or cancelled dialog delivers no answers.
                pending?.complete(answers.isNotEmpty())
            }
    }

    /** Let go of [activity], unless another has attached since. A request under way still waits. */
    fun detach(activity: ComponentActivity) {
        if (this.activity !== activity) return
        this.activity = null
        launcher = null
    }

    override fun granted(name: String): Boolean = context.checkSelfPermission(name) == PackageManager.PERMISSION_GRANTED

    override fun showsRationale(name: String): Boolean = activity?.shouldShowRequestPermissionRationale(name) ?: false

    override suspend fun request(names: List<String>): Boolean =
        withContext(main) {
            val launcher = launcher ?: return@withContext false
            val answer = CompletableDeferred<Boolean>()
            pending = answer
            try {
                launcher.launch(names.toTypedArray())
                answer.await()
            } finally {
                if (pending === answer) pending = null
            }
        }
}
