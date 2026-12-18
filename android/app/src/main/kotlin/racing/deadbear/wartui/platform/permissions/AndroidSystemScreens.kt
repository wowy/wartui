package racing.deadbear.wartui.platform.permissions

import android.app.Activity
import android.bluetooth.BluetoothAdapter
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.withContext

/**
 * [SystemScreens] on Android, started from the attached activity, which attaches itself as it
 * does to [AndroidPermissionPlatform]. With none attached, each does nothing.
 *
 * The enable-Bluetooth prompt needs `BLUETOOTH_CONNECT`, and the radio stack reports "not
 * authorized" before "radio off", so the grant comes first: without it the prompt is not shown.
 * The prompt takes its turn in [prompts], since it can hide the USB dialog as a permission
 * request can.
 */
class AndroidSystemScreens(
    private val context: Context,
    private val gate: PermissionGate,
    private val prompts: SystemPrompts,
    private val main: CoroutineDispatcher,
) : SystemScreens {
    @Volatile
    private var activity: ComponentActivity? = null

    /** Read and written on [main] alone, as are [pending]. */
    private var launcher: ActivityResultLauncher<Intent>? = null
    private var pending: CompletableDeferred<Boolean>? = null

    fun attach(activity: ComponentActivity) {
        this.activity = activity
        launcher =
            activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
                pending?.complete(result.resultCode == Activity.RESULT_OK)
            }
    }

    /** Let go of [activity], unless another has attached since. A prompt under way still waits. */
    fun detach(activity: ComponentActivity) {
        if (this.activity !== activity) return
        this.activity = null
        launcher = null
    }

    override fun appSettings() =
        open(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)))

    override fun bluetoothSettings() = open(Intent(Settings.ACTION_BLUETOOTH_SETTINGS))

    override fun locationSettings() = open(Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS))

    override fun developerOptions() = open(Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS), orSettings = true)

    override fun aboutPhone() = open(Intent(Settings.ACTION_DEVICE_INFO_SETTINGS), orSettings = true)

    /** Start [intent]'s screen, or, with [orSettings], the phone's settings where it has none. */
    private fun open(
        intent: Intent,
        orSettings: Boolean = false,
    ) {
        val activity = activity ?: return
        try {
            activity.startActivity(intent)
        } catch (e: ActivityNotFoundException) {
            // A phone's build may leave a settings screen out.
            Log.w(TAG, "the phone has no screen for ${intent.action}", e)
            if (orSettings) open(Intent(Settings.ACTION_SETTINGS))
        }
    }

    /**
     * Answers with the prompt's result, not the adapter's state: the adapter may still be turning
     * on when the prompt returns, and would read an accepted prompt as refused.
     */
    override suspend fun enableBluetooth(): Boolean =
        prompts.alone {
            withContext(main) {
                if (gate.state.value.bluetooth != Grant.Granted) return@withContext false
                val launcher = launcher ?: return@withContext false
                val answer = CompletableDeferred<Boolean>()
                pending = answer
                try {
                    launcher.launch(Intent(BluetoothAdapter.ACTION_REQUEST_ENABLE))
                    answer.await()
                } finally {
                    if (pending === answer) pending = null
                }
            }
        }

    private companion object {
        const val TAG = "wartui"
    }
}
