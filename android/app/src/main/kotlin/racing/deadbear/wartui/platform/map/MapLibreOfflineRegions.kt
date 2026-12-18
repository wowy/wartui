package racing.deadbear.wartui.platform.map

import android.content.Context
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.maplibre.android.geometry.LatLngBounds
import org.maplibre.android.offline.OfflineManager
import org.maplibre.android.offline.OfflineRegion
import org.maplibre.android.offline.OfflineRegionError
import org.maplibre.android.offline.OfflineRegionStatus
import org.maplibre.android.offline.OfflineTilePyramidRegionDefinition
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.ui.map.Basemap
import racing.deadbear.wartui.ui.map.MapLibreSetup
import racing.deadbear.wartui.ui.map.uri
import java.io.File
import java.io.IOException
import kotlin.coroutines.resume
import kotlin.time.Duration.Companion.seconds

/**
 * [OfflineRegions] over MapLibre's `OfflineManager`, on `mbgl-offline.db` in the app's files, where
 * MapLibre's `FileSource` puts it unless the manifest asks for external storage, which this one
 * does not. MapLibre is set up on [main], as it is for a map, and answers there. Only [configure]
 * leaves it unset up, so a start that never opens the map does not load its native library.
 *
 * MapLibre packs the database after each clear and each region deleted, so the file shrinks with
 * no call of the app's: its offline database runs `VACUUM`, or `incremental_vacuum` once the file
 * is set for it, unless `runPackDatabaseAutomatically(false)`, which the app never calls.
 *
 * A region names its style by [STYLE_URL], where the streets' style is stored first: MapLibre's
 * offline download asks for a region's style over the network, and waits for good on an
 * `asset://` one. The map loads the same style from its asset, and asks for the same tile URLs, so
 * it draws the kept tiles.
 *
 * MapLibre keeps one observer for a region, so a region listed or read sets none: only its
 * download does, as its collection starts and before the region goes active. A region reports only
 * while active, and then about one status for each resource that lands.
 */
class MapLibreOfflineRegions(
    context: Context,
    private val main: CoroutineDispatcher,
    private val io: CoroutineDispatcher,
    private val log: AppLog,
) : OfflineRegions {
    private val app = context.applicationContext

    override suspend fun exists(): Boolean = withContext(io) { database().exists() }

    // A missing file reads as 0 bytes.
    override suspend fun bytes(): Long = withContext(io) { database().length() }

    override suspend fun regions(): List<KeptRegion>? =
        answer<List<KeptRegion>?>("offline regions not read") { manager, done ->
            manager.listOfflineRegions(
                object : OfflineManager.ListOfflineRegionsCallback {
                    override fun onList(offlineRegions: Array<OfflineRegion>?) {
                        done(offlineRegions.orEmpty().map(::MapLibreRegion))
                    }

                    override fun onError(error: String) {
                        log.warn("offline regions not read")
                        done(null)
                    }
                },
            )
        }

    override suspend fun create(
        area: KeepArea,
        plan: KeptPlan,
    ): KeptRegion? {
        val style =
            try {
                withContext(io) { app.assets.open(STYLE_ASSET).use { it.readBytes() } }
            } catch (error: IOException) {
                log.warn("offline region not made: the style did not read (${error::class.simpleName})")
                return null
            }
        val definition =
            OfflineTilePyramidRegionDefinition(
                STYLE_URL,
                LatLngBounds.from(area.north, area.east, area.south, area.west),
                area.minZoom.toDouble(),
                area.maxZoom.toDouble(),
                app.resources.displayMetrics.density,
                false,
            )
        return answer<KeptRegion?>("offline region not made") { manager, done ->
            // Never expiring, so the download reads it and asks nothing for it.
            manager.putResourceWithUrl(STYLE_URL, style, 0, 0, null, false)
            manager.createOfflineRegion(
                definition,
                plan.encode(),
                object : OfflineManager.CreateOfflineRegionCallback {
                    override fun onCreate(offlineRegion: OfflineRegion) {
                        done(MapLibreRegion(offlineRegion))
                    }

                    override fun onError(error: String) {
                        log.warn("offline region not made")
                        done(null)
                    }
                },
            )
        }
    }

    override suspend fun clearAmbient(): Boolean =
        answer("map tiles not cleared") { manager, done ->
            manager.clearAmbientCache(
                object : OfflineManager.FileSourceCallback {
                    override fun onSuccess() {
                        log.info("map tiles cleared")
                        done(true)
                    }

                    override fun onError(message: String) {
                        log.warn("map tiles not cleared: $message")
                        done(false)
                    }
                },
            )
        } ?: false

    override suspend fun configure(
        ambientBytes: Long,
        errorsLogged: Boolean,
    ) = withContext(main) { MapLibreSetup.configure(ambientBytes, errorsLogged) }

    override fun limitRequests(perHost: Int) = MapLibreSetup.limitRequests(perHost)

    override suspend fun restoreRequests() = MapLibreSetup.restoreRequests()

    private fun database() = File(app.filesDir, DATABASE)

    /**
     * MapLibre's answer to what [start] asks, on [main] once MapLibre is set up: null when it does
     * not answer in time, which [what] logs. One that never answered would hold its caller.
     */
    private suspend fun <T> answer(
        what: String,
        start: (OfflineManager, (T) -> Unit) -> Unit,
    ): T? {
        val answered =
            withContext(main) {
                MapLibreSetup.ensure(app)
                withTimeoutOrNull(TIMEOUT) {
                    suspendCancellableCoroutine { done ->
                        start(OfflineManager.getInstance(app)) { done.resume(Answer(it)) }
                    }
                }
            }
        if (answered == null) log.warn("$what: timed out")
        return answered?.value
    }

    /** An answer that may itself be null, told apart from none. */
    private class Answer<T>(
        val value: T,
    )

    /** One region, on [main] as MapLibre's callbacks are. */
    private inner class MapLibreRegion(
        private val region: OfflineRegion,
    ) : KeptRegion {
        override val id: Long = region.id

        @Volatile
        override var plan: KeptPlan? = KeptPlan.decode(region.metadata)
            private set

        override fun download(): Flow<RegionEvent> =
            callbackFlow {
                region.setObserver(
                    object : OfflineRegion.OfflineRegionObserver {
                        override fun onStatusChanged(status: OfflineRegionStatus) {
                            trySend(RegionEvent.Status(status.read()))
                        }

                        override fun onError(error: OfflineRegionError) {
                            trySend(RegionEvent.Error(reasonOf(error.reason)))
                        }

                        override fun mapboxTileCountLimitExceeded(limit: Long) {
                            trySend(RegionEvent.TileLimit)
                        }
                    },
                )
                region.setDownloadState(OfflineRegion.STATE_ACTIVE)
                awaitClose { region.setObserver(null) }
            }.buffer(Channel.UNLIMITED).flowOn(main)

        override suspend fun status(): RegionStatus? =
            answer("offline region not read") { _, done ->
                region.getStatus(
                    object : OfflineRegion.OfflineRegionStatusCallback {
                        override fun onStatus(status: OfflineRegionStatus?) {
                            done(status?.read())
                        }

                        override fun onError(error: String?) {
                            log.warn("offline region not read")
                            done(null)
                        }
                    },
                )
            }

        override suspend fun setActive(active: Boolean) =
            withContext(main) {
                region.setDownloadState(if (active) OfflineRegion.STATE_ACTIVE else OfflineRegion.STATE_INACTIVE)
            }

        override suspend fun delete(): Boolean =
            answer("offline region not deleted") { _, done ->
                region.delete(
                    object : OfflineRegion.OfflineRegionDeleteCallback {
                        override fun onDelete() {
                            done(true)
                        }

                        override fun onError(error: String) {
                            log.warn("offline region not deleted")
                            done(false)
                        }
                    },
                )
            } ?: false

        override suspend fun markDone(): Boolean {
            val done = plan?.copy(done = true) ?: return false
            val marked =
                answer("offline region not marked done") { _, answered ->
                    region.updateMetadata(
                        done.encode(),
                        object : OfflineRegion.OfflineRegionUpdateMetadataCallback {
                            override fun onUpdate(metadata: ByteArray) {
                                answered(true)
                            }

                            override fun onError(error: String) {
                                log.warn("offline region not marked done")
                                answered(false)
                            }
                        },
                    )
                } ?: false
            if (marked) plan = done
            return marked
        }
    }

    private companion object {
        /** MapLibre's ambient cache and offline regions, named by its native `FileSource`. */
        const val DATABASE = "mbgl-offline.db"

        /** The streets' style, as the map loads it. */
        val STYLE_ASSET = Basemap.Streets.uri.removePrefix("asset://")

        /** Where a region finds the streets' style: a URL no request reaches, in a reserved domain. */
        const val STYLE_URL = "https://wartui.invalid/style-dark.json"
        val TIMEOUT = 10.seconds

        fun OfflineRegionStatus.read() = RegionStatus(completedTileCount, completedResourceSize, isComplete)

        fun reasonOf(reason: String): RegionErrorReason =
            when (reason) {
                OfflineRegionError.REASON_NOT_FOUND -> RegionErrorReason.NotFound
                OfflineRegionError.REASON_SERVER -> RegionErrorReason.Server
                OfflineRegionError.REASON_CONNECTION -> RegionErrorReason.Connection
                else -> RegionErrorReason.Other
            }
    }
}
