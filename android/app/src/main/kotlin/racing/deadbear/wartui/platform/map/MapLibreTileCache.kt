package racing.deadbear.wartui.platform.map

import android.content.Context
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.maplibre.android.offline.OfflineManager
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.ui.map.MapLibreSetup
import java.io.File
import kotlin.coroutines.resume
import kotlin.time.Duration.Companion.seconds

/**
 * [TileCache] over MapLibre's ambient cache, `mbgl-offline.db` in the app's files, where
 * MapLibre's `FileSource` puts it unless the manifest asks for external storage, which this one
 * does not. With no file there no map has run, so there is nothing to clear and MapLibre is not set
 * up for it. Otherwise MapLibre is set up on [main], as it is for a map, and answers there.
 */
class MapLibreTileCache(
    private val context: Context,
    private val main: CoroutineDispatcher,
    private val io: CoroutineDispatcher,
    private val log: AppLog,
) : TileCache {
    override suspend fun clear() {
        if (!withContext(io) { File(context.filesDir, DATABASE).exists() }) return
        val answered =
            withContext(main) {
                MapLibreSetup.ensure(context)
                // A clear that never answers would hold the caller's loop; the next start tries again.
                withTimeoutOrNull(TIMEOUT) {
                    suspendCancellableCoroutine { done ->
                        OfflineManager.getInstance(context).clearAmbientCache(
                            object : OfflineManager.FileSourceCallback {
                                override fun onSuccess() {
                                    log.info("map tiles cleared")
                                    done.resume(Unit)
                                }

                                override fun onError(message: String) {
                                    // A clear that fails is tried again at the next start while streets are off.
                                    log.warn("map tiles not cleared: $message")
                                    done.resume(Unit)
                                }
                            },
                        )
                    }
                }
            }
        if (answered == null) log.warn("map tiles not cleared: timed out")
    }

    private companion object {
        /** MapLibre's ambient cache, named by its native `FileSource`. */
        const val DATABASE = "mbgl-offline.db"
        val TIMEOUT = 10.seconds
    }
}
