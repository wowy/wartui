package racing.deadbear.wartui.platform.map

import android.content.Context
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import org.maplibre.android.offline.OfflineManager
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.ui.map.MapLibreSetup
import kotlin.coroutines.resume

/**
 * [TileCache] over MapLibre's ambient cache, `mbgl-offline.db` in the app's files. MapLibre is set
 * up on [main], as it is for a map, and answers there.
 */
class MapLibreTileCache(
    private val context: Context,
    private val main: CoroutineDispatcher,
    private val log: AppLog,
) : TileCache {
    override suspend fun clear() =
        withContext(main) {
            MapLibreSetup.ensure(context)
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
