package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.flow.Flow

/**
 * MapLibre's tile database, `mbgl-offline.db`: its offline regions, which hold the kept streets,
 * and its ambient cache, which holds the saved ones. Every MapLibre call the kept and saved streets
 * make is behind it, so [KeptStreets] runs in a JVM test.
 *
 * A call MapLibre answers with an error, or does not answer in time, is logged here and returns
 * its empty value. None throws.
 */
interface OfflineRegions {
    /** Whether the database file exists. With none no map has run, and there is nothing to read. */
    suspend fun exists(): Boolean

    /** The database file's size in bytes, the kept streets included: 0 with no file. */
    suspend fun bytes(): Long

    /**
     * Every offline region, or null when they cannot be read: none listed is not the same as none
     * there, so a caller about to make one can refuse.
     */
    suspend fun regions(): List<KeptRegion>?

    /** A new offline region over the streets' style in [area], holding [plan], or null when none can be made. */
    suspend fun create(
        area: KeepArea,
        plan: KeptPlan,
    ): KeptRegion?

    /** Delete the ambient cache's tiles. Whether MapLibre says it did. */
    suspend fun clearAmbient(): Boolean

    /**
     * Cap the ambient cache at [ambientBytes], which MapLibre counts the offline regions against,
     * and add MapLibre's error lines to the log while [errorsLogged]. It never sets MapLibre up.
     */
    suspend fun configure(
        ambientBytes: Long,
        errorsLogged: Boolean,
    )

    /** At most [perHost] map requests in flight to one host, until [restoreRequests]. */
    fun limitRequests(perHost: Int)

    /**
     * MapLibre's own per-host limit again, once each map request in OkHttp's dispatcher as it is
     * called, queued or running, is canceled or finished, or after a bound. MapLibre cancels a
     * stopped keep's requests on its own threads some time after [KeptRegion.setActive] returns,
     * 150–290 ms on an emulator, and raising the limit before that would send the queued ones at
     * once. A request made after the call is not waited for.
     */
    suspend fun restoreRequests()
}

/**
 * One offline region. Listing or reading one never touches its download: MapLibre keeps one
 * observer for a region, so only [download] sets it.
 */
interface KeptRegion {
    /** MapLibre's id for it, which grows with each region made: the highest is the newest. */
    val id: Long

    /** What it was planned as, from its metadata: null when that cannot be read. */
    val plan: KeptPlan?

    /**
     * Start its download and report what it does. Collecting sets the region's observer, then
     * makes the region active, so nothing it reports is missed; closing clears the observer and
     * leaves the region active, which [setActive] stops.
     */
    fun download(): Flow<RegionEvent>

    /** What it holds now, or null when that cannot be read. */
    suspend fun status(): RegionStatus?

    /** Start or stop its download. Stopped, it keeps what landed. [download] starts it. */
    suspend fun setActive(active: Boolean)

    /** Delete it and the tiles no other region holds. Whether MapLibre says it did. */
    suspend fun delete(): Boolean

    /**
     * Mark it finished in its metadata: its [plan], with [KeptPlan.done] set. Whether MapLibre says
     * it did; false with no plan to mark.
     */
    suspend fun markDone(): Boolean
}

/** A box in degrees and the zooms to keep within it. */
data class KeepArea(
    val south: Double,
    val west: Double,
    val north: Double,
    val east: Double,
    val minZoom: Int,
    val maxZoom: Int,
)

/**
 * What a region was planned as, the only thing the phone stores beside MapLibre's own definition:
 * the held line reads it after a restart. It holds neither the center nor the box.
 *
 * [done] marks a region whose keep ended kept or capped. MapLibre's own status cannot say so: a
 * capped region is incomplete there, and a region whose keep never ended, as when Android killed
 * the app mid-download, looks like one still running. Metadata without the flag reads as not done.
 */
data class KeptPlan(
    val tiles: UInt,
    val top: UByte,
    val done: Boolean = false,
) {
    /** The region's metadata: `{"tiles":2475,"top":13,"done":false}`. */
    fun encode(): ByteArray = """{"tiles":$tiles,"top":$top,"done":$done}""".toByteArray(Charsets.UTF_8)

    companion object {
        private val TILES = Regex(""""tiles"\s*:\s*(\d+)""")
        private val TOP = Regex(""""top"\s*:\s*(\d+)""")
        private val DONE = Regex(""""done"\s*:\s*true""")

        /** The plan [metadata] holds, or null when it holds none. */
        fun decode(metadata: ByteArray): KeptPlan? {
            val text = metadata.toString(Charsets.UTF_8)
            val tiles =
                TILES
                    .find(text)
                    ?.groupValues
                    ?.get(1)
                    ?.toUIntOrNull() ?: return null
            val top =
                TOP
                    .find(text)
                    ?.groupValues
                    ?.get(1)
                    ?.toUByteOrNull() ?: return null
            return KeptPlan(tiles, top, done = DONE.containsMatchIn(text))
        }
    }
}

/** What a region holds. */
data class RegionStatus(
    /** The tiles it holds. */
    val tiles: Long,
    /** The bytes it holds, every resource counted. */
    val bytes: Long,
    /** Every resource it was planned with has landed. */
    val complete: Boolean,
)

/** What a region's download reports. */
sealed interface RegionEvent {
    /** It holds [status] now. */
    data class Status(
        val status: RegionStatus,
    ) : RegionEvent

    /**
     * A request failed for [reason], which MapLibre tries again on its own. MapLibre's message is
     * not kept: it can name the resource's URL, whose `z/x/y` says where the map looked.
     */
    data class Error(
        val reason: RegionErrorReason,
    ) : RegionEvent

    /** MapLibre's own tile count limit stopped it. */
    data object TileLimit : RegionEvent
}

/** Why a region's request failed, as MapLibre names it. */
enum class RegionErrorReason {
    NotFound,
    Server,
    Connection,
    Other,
}
