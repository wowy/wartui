package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.distinctUntilChangedBy
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.produceIn
import kotlinx.coroutines.flow.sample
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.StreetsEnd
import racing.deadbear.wartui.core.StreetsFault
import racing.deadbear.wartui.core.StreetsHeld
import racing.deadbear.wartui.core.StreetsOrder
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/**
 * The most bytes one streets keep holds, by OpenFreeMap's terms. Until the kept streets are
 * measured, the ambient cache's cap leaves this much room for them.
 */
internal const val KEEP_ROOM = 50_000_000L

/**
 * The saved streets and the kept streets, which share MapLibre's tile database: one owner, so a
 * keep's download and a clear never overlap.
 *
 * **Up to five kept areas, a region each, replaced only by a good keep.** A new order makes its
 * region beside the kept ones and downloads it. The core decides what the keep does to the others,
 * by OpenFreeMap's terms and the five-area bound, and names the region it replaces in the order's
 * `replaces`: an area whose center lies near the keep's, or the oldest with five kept. This class
 * only obeys it. Ended kept or capped, the keep deletes that region, if it was listed as the keep
 * started, and no other; with none named it adds an area. Ended failed, or left the model by
 * CANCEL or the streets turned off, it deletes its own region and every area stays as it was: a
 * keep lost to no signal costs the operator nothing they had. Nothing is reported of an order that
 * left: the core ended it. When the regions cannot be listed a keep makes none, since it could not
 * delete the one it replaces after. [remove] deletes one area on the operator's confirm, never
 * while a keep runs. CLEAR stops a keep and deletes every region.
 *
 * **A finished region is marked.** A keep that ends kept or capped marks its region done
 * ([KeptPlan.done]) before it deletes the one it replaces, and a mark that fails ends it failed for
 * storage, so that area stays. A keep that never reaches its end, as when Android kills the app
 * mid-download, or whose region would not delete, leaves an unmarked region: each measure deletes
 * any but the one downloading, so it never shows as held nor takes room. So does a region whose
 * plan does not decode, which holds no center the core could place a keep against.
 *
 * **OpenFreeMap's terms.** The core plans at most 3,000 tiles. Here the download makes at most the
 * order's `parallel` requests to one host, and stops before the order's `maxBytes`: the requests
 * in flight as the cap is met still land, so it stops [IN_FLIGHT_BYTES] short for each. MapLibre
 * reports its bytes once per batch of 64 resources, so the cap is checked per batch, and a batch
 * that lands past the stop point still holds.
 *
 * **The ambient cap.** MapLibre counts the offline regions against its ambient cache's cap and
 * never evicts them, so the cap is the saved streets' size and the kept streets' bytes together,
 * which leaves the saved streets their own room. Until the kept streets are measured it leaves
 * [KEEP_ROOM] for them, so nothing saved is evicted on a guess. While a keep runs every area is
 * still held, the one it replaces included, so the cap leaves the order's `maxBytes` on top of them.
 *
 * **A keep fails on a stall.** MapLibre retries a failed request on its own and reports each
 * failure, so one transient failure, or one tile the host lacks, ends nothing. A keep fails once no
 * status has shown more tiles or bytes for [STALL], from its start on, whether a request failed or
 * none answered. Every way a download stalls is the network's: a fault of storage is one before
 * it, a region that cannot be listed or made. MapLibre's own tile count limit ends it at once.
 *
 * **What the core hears.** Progress at most twice a second, and [MapIntent.StreetsHeld], every done
 * region: after each keep, after each clear and removal, and at [refreshHeld], which MapLibre's
 * setup for a map and the Settings tab's `map` page call. A keep's end tells what is held first,
 * then the last count, then how the keep ended: the core offers REFRESH again on the end and places
 * the next keep against the areas it last heard, which by then hold the new one and lack the one it
 * replaced. Nothing is measured at start: reading a region sets MapLibre
 * up, which loads its native library, and a start that never shows the map or its settings does
 * not pay for that. A region's metadata holds the tiles planned, the top zoom, the order's center,
 * radius and time, and whether its keep finished ([KeptPlan]), so the areas survive a restart.
 *
 * **The log** says a keep started, with its zooms and tiles, that a request failed, by MapLibre's
 * reason alone, and how it ended, with its tiles and bytes. MapLibre's message for a failure can
 * name the resource's URL, whose `z/x/y` says where the map looked, so it is never logged, and no
 * line names a center, a box or a tile.
 */
class KeptStreets(
    private val regions: OfflineRegions,
    private val log: AppLog,
) : TileCache,
    StreetsKeeper {
    /** Held while the running keep is stopped or replaced. A keep never takes it. */
    private val control = Mutex()

    /** Held while the regions, the ambient cache or its cap change. */
    private val database = Mutex()

    /** The keep running, under [control]. */
    private var running: Job? = null

    /** The core, while [follow] runs. */
    @Volatile
    private var report: ((MapIntent) -> Unit)? = null

    /** The saved streets' cap, under [database]: null until the preferences are read. */
    private var saved: Long? = null
    private var errorsLogged = false

    /** The kept streets' bytes, under [database]: null until measured. */
    private var kept: Long? = null

    /** The running keep's byte cap, under [database], which the ambient cap leaves room for: null with none. */
    private var keeping: Long? = null

    /**
     * The id of the region the running keep downloads, under [database]: null with none. What the
     * phone holds is the other regions until the keep ends kept or capped.
     */
    private var downloading: Long? = null

    override suspend fun follow(
        orders: Flow<StreetsOrder?>,
        report: (MapIntent) -> Unit,
    ) {
        this.report = report
        try {
            coroutineScope {
                orders.distinctUntilChangedBy { it?.id }.collect { order ->
                    control.withLock {
                        running?.cancelAndJoin()
                        running = order?.let { launch { keep(it, report) } }
                    }
                }
            }
        } finally {
            this.report = null
        }
    }

    /**
     * Stop any running keep, then delete every kept region and the saved streets, and tell the core
     * what the phone holds after: none, unless a region would not go.
     */
    override suspend fun clear() {
        control.withLock {
            running?.cancelAndJoin()
            running = null
            database.withLock {
                // With no file no map has run, so there is nothing to clear and MapLibre is not set up for it.
                if (regions.exists()) {
                    regions.regions()?.forEach { it.drop() }
                    regions.clearAmbient()
                }
                measure()
            }
        }
    }

    override suspend fun refreshHeld() = database.withLock { measure() }

    /**
     * Delete the region [id] names and tell the core what is left. While a keep runs it does
     * nothing: the keep's order was placed against the areas as they stood, and may name this one.
     * Holding [control] keeps a new order from starting until the region is gone.
     */
    override suspend fun remove(id: Long) {
        control.withLock {
            if (running?.isActive == true) return
            database.withLock {
                // With no file no map has run, so there is nothing to remove.
                if (regions.exists()) regions.regions()?.firstOrNull { it.id == id }?.drop()
                measure()
            }
        }
    }

    override suspend fun bytes(): Long = regions.bytes()

    override suspend fun configure(
        cacheBytes: Long,
        errorsLogged: Boolean,
    ) = database.withLock {
        saved = cacheBytes
        this.errorsLogged = errorsLogged
        applyCap()
    }

    private suspend fun keep(
        order: StreetsOrder,
        report: (MapIntent) -> Unit,
    ) {
        // The regions held as the keep starts, among which a good end drops the one it replaces.
        var old: List<KeptRegion> = emptyList()
        val region =
            database.withLock {
                // Unlisted, the region it replaces could not be deleted once the new one is kept.
                old = regions.regions() ?: return@withLock null
                kept = bytesOf(old.associateWith { it.status() })
                keeping = order.maxBytes.toLong()
                applyCap()
                regions.create(area(order), planOf(order))?.also { downloading = it.id }
            }
        log.info("streets keep started: zoom ${order.minZoom}-${order.topZoom}, ${order.tiles} tiles")
        if (region == null) {
            report(MapIntent.StreetsEnded(order.id, StreetsEnd.Failed(StreetsFault.STORAGE)))
            log.info("streets keep ended: failed storage, 0 tiles, 0 bytes")
            database.withLock {
                keeping = null
                measure()
            }
            return
        }
        val latest = MutableStateFlow<RegionStatus?>(null)
        var end: StreetsEnd? = null
        regions.limitRequests(order.parallel.toInt())
        try {
            end = download(region, order, latest, report)
        } finally {
            withContext(NonCancellable) {
                // MapLibre keeps up to 20 requests queued against the limit. Stop the download, then
                // wait for MapLibre's cancels before raising it, so they never go at once, and every
                // request of this keep is canceled or finished before its end is told.
                try {
                    region.setActive(false)
                } finally {
                    // Restored whether or not the stop went through, or the limit stays narrow.
                    regions.restoreRequests()
                }
                // A good end holds only once the region is marked done.
                end =
                    when (val ended = end) {
                        StreetsEnd.Kept, StreetsEnd.Capped -> if (region.markDone()) ended else StreetsEnd.Failed(StreetsFault.STORAGE)
                        is StreetsEnd.Failed, null -> ended
                    }
                // The core offers REFRESH again once it hears the end, and places the next keep
                // against the areas it last heard, so they are told first.
                database.withLock {
                    when (end) {
                        StreetsEnd.Kept, StreetsEnd.Capped -> old.filter { it.id.toULong() == order.replaces }.forEach { it.drop() }
                        is StreetsEnd.Failed, null -> region.delete()
                    }
                    downloading = null
                    keeping = null
                    measure()
                }
                val last = latest.value
                end?.let { end ->
                    last?.let { report(progressOf(order, it)) }
                    report(MapIntent.StreetsEnded(order.id, end))
                }
                val outcome = end?.let(::outcomeOf) ?: "stopped"
                log.info("streets keep ended: $outcome, ${last?.tiles ?: 0} tiles, ${last?.bytes ?: 0} bytes")
            }
        }
    }

    /**
     * Run [region]'s download until it ends, reporting its progress, and say how it ended. A
     * cancel ends it with no answer. It leaves the region active.
     *
     * The stall watch starts with the download and starts again with each status that shows
     * progress, so a download that never reports fails as well as one that stops.
     */
    @OptIn(FlowPreview::class)
    private suspend fun download(
        region: KeptRegion,
        order: StreetsOrder,
        latest: MutableStateFlow<RegionStatus?>,
        report: (MapIntent) -> Unit,
    ): StreetsEnd =
        coroutineScope {
            val progress = launch { latest.filterNotNull().sample(PROGRESS_EVERY).collect { report(progressOf(order, it)) } }
            val stopAt = order.maxBytes.toLong() - order.parallel.toLong() * IN_FLIGHT_BYTES
            val events = region.download().produceIn(this)
            // The last failure's reason, while no progress has followed it, and the wait for progress.
            var failed: RegionErrorReason? = null
            var stall = launch { delay(STALL) }
            var warned = false
            var end: StreetsEnd? = null
            while (end == null) {
                end =
                    select {
                        events.onReceive { event ->
                            when (event) {
                                is RegionEvent.Status -> {
                                    val before = latest.value
                                    latest.value = event.status
                                    if (before == null || event.status.tiles > before.tiles || event.status.bytes > before.bytes) {
                                        failed = null
                                        stall.cancel()
                                        stall = launch { delay(STALL) }
                                    }
                                    when {
                                        event.status.complete -> StreetsEnd.Kept
                                        event.status.bytes >= stopAt -> StreetsEnd.Capped
                                        else -> null
                                    }
                                }

                                is RegionEvent.Error -> {
                                    if (!warned) {
                                        log.warn("streets keep: a request failed (${event.reason}); MapLibre tries it again")
                                        warned = true
                                    }
                                    failed = event.reason
                                    null
                                }

                                RegionEvent.TileLimit -> {
                                    StreetsEnd.Failed(StreetsFault.NETWORK)
                                }
                            }
                        }
                        stall.onJoin { StreetsEnd.Failed(faultOf(failed)) }
                    }
            }
            stall.cancel()
            events.cancel()
            progress.cancel()
            end
        }

    /**
     * Read what the phone holds, under [database]: set the cap by every region's bytes, and tell
     * the core every done region, oldest made first. The region a keep downloads is not held yet,
     * so it counts in neither: the keep's own room covers it. A region whose status cannot be read
     * counts as [KEEP_ROOM] and is told as holding nothing, so the core still counts it toward the
     * five and can place a keep against it. Regions that cannot be listed change nothing: the cap
     * and the core keep what they had.
     */
    private suspend fun measure() {
        if (!regions.exists()) {
            kept = 0
            applyCap()
            report?.invoke(MapIntent.StreetsHeld(emptyList()))
            return
        }
        val listed = regions.regions()?.filter { it.id != downloading } ?: return
        // Left by a keep that never ended, or whose region would not delete, or by a plan that does not decode.
        val unfinished = listed.filterNot { it.done }
        val gone = unfinished.filter { it.drop() }.map { it.id }.toSet()
        val left = listed.filterNot { it.id in gone }
        val statuses = left.associateWith { it.status() }
        kept = bytesOf(statuses)
        applyCap()
        val held = left.filter { it.done }.sortedBy { it.id }.mapNotNull { heldOf(it, statuses[it]) }
        report?.invoke(MapIntent.StreetsHeld(held))
    }

    /**
     * Under [database]. Nothing until the preferences give the saved streets' cap. While a keep
     * runs, its whole cap is room beside the kept area, whatever has landed.
     */
    private suspend fun applyCap() {
        val saved = saved ?: return
        regions.configure(saved + (kept ?: KEEP_ROOM) + (keeping ?: 0), errorsLogged)
    }

    /** Stop and delete it. Whether MapLibre says it went. */
    private suspend fun KeptRegion.drop(): Boolean {
        setActive(false)
        return delete()
    }

    /** Its keep ended kept or capped. Metadata that will not decode reads as not done. */
    private val KeptRegion.done: Boolean get() = plan?.done == true

    private companion object {
        /**
         * The bytes one request in flight may still land once the cap is met. MapLibre reports bytes
         * per batch of 64 resources, so the keep sees the cap met only as a batch ends.
         */
        const val IN_FLIGHT_BYTES = 512L * 1024

        val PROGRESS_EVERY = 500.milliseconds

        /** How long a keep waits for progress before it fails. */
        val STALL = 30.seconds

        fun area(order: StreetsOrder) =
            KeepArea(order.south, order.west, order.north, order.east, order.minZoom.toInt(), order.topZoom.toInt())

        fun progressOf(
            order: StreetsOrder,
            status: RegionStatus,
        ) = MapIntent.StreetsProgress(order.id, status.tiles.toUIntClamped(), status.bytes.coerceAtLeast(0).toULong())

        /** The bytes of regions with [statuses], one that cannot be read as a whole keep's. */
        fun bytesOf(statuses: Map<KeptRegion, RegionStatus?>): Long = statuses.values.sumOf { it?.bytes ?: KEEP_ROOM }

        /** What [order] plans, with its center, radius and time, so the core can read it back. */
        fun planOf(order: StreetsOrder) = KeptPlan(order.tiles, order.topZoom, order.lat, order.lon, order.meters, order.keptUnix)

        /** None without a plan; no tiles or bytes without a [status], since the area is still held. */
        fun heldOf(
            region: KeptRegion,
            status: RegionStatus?,
        ): StreetsHeld? {
            val plan = region.plan ?: return null
            return StreetsHeld(
                id = region.id.toULong(),
                tiles = status?.tiles?.toUIntClamped() ?: 0u,
                of = plan.tiles,
                topZoom = plan.top,
                bytes = status?.bytes?.coerceAtLeast(0)?.toULong() ?: 0uL,
                lat = plan.lat,
                lon = plan.lon,
                meters = plan.meters,
                keptUnix = plan.kept,
            )
        }

        /** Every reason MapLibre gives is a request's, so the network's; a stall with none is too. */
        fun faultOf(reason: RegionErrorReason?): StreetsFault =
            when (reason) {
                RegionErrorReason.NotFound,
                RegionErrorReason.Server,
                RegionErrorReason.Connection,
                RegionErrorReason.Other,
                null,
                -> StreetsFault.NETWORK
            }

        fun outcomeOf(end: StreetsEnd): String =
            when (end) {
                StreetsEnd.Kept -> {
                    "kept"
                }

                StreetsEnd.Capped -> {
                    "capped"
                }

                is StreetsEnd.Failed -> {
                    when (end.v1) {
                        StreetsFault.NETWORK -> "failed network"
                        StreetsFault.STORAGE -> "failed storage"
                    }
                }
            }

        fun Long.toUIntClamped(): UInt = coerceIn(0L, UInt.MAX_VALUE.toLong()).toUInt()
    }
}
