package racing.deadbear.wartui.source

import kotlinx.coroutines.flow.Flow
import racing.deadbear.wartui.core.CellResult
import racing.deadbear.wartui.core.CellTech
import racing.deadbear.wartui.core.SourceTally

/** The phone's cellular radio. It names no Android type, so the pump's rules run in a JVM test. */
interface CellScanner {
    /** Whether the phone has cellular radio access at all. Without it, no request can be made. */
    val hasCellular: Boolean

    /**
     * Ask the modem for the cells it hears now, and wait for its answer. Android may answer with
     * cells it gave before, under their old stamps, and may never answer.
     */
    suspend fun request(): CellAnswer

    /** Whether airplane mode is on, which switches the cellular radio off. */
    fun airplaneMode(): Flow<Boolean>

    /** Whether location services are on. With them off, Android gives no cells. */
    fun locationEnabled(): Flow<Boolean>

    /** The technologies the phone hears, as a source names its capabilities: `GSM, WCDMA, LTE, NR`. */
    fun technologies(): String
}

/** What a request for cells came to. */
sealed interface CellAnswer {
    /** The modem answered. No cells is an answer too: a phone out of coverage hears none. */
    data class Heard(
        val cells: List<PlatformCell>,
    ) : CellAnswer

    data class Failed(
        val why: CellFailure,
    ) : CellAnswer
}

/** Why a request gave no answer. [key] names it on a bench's line. */
enum class CellFailure(
    val key: String,
) {
    /** The modem took too long, by Android's own limit. */
    Timeout("timeout"),

    /** The modem reported an error. */
    Modem("modem"),

    /** Android refused the request for want of a grant. */
    Refused("refused"),

    /** The phone's telephony service could not take the request. */
    Unavailable("unavailable"),
}

/**
 * One cell as the platform gave it, in this package's terms rather than Android's: the core decides
 * which are sightings, so an unknown area, cell ID or signal keeps the value Android uses for one.
 * [registered] is a cell the phone is camped on or connected to, and the rest are its neighbors.
 * [timestampMs] is when it was heard, on the phone's monotonic clock.
 *
 * It is not a data class, whose generated text would print the identity.
 */
class PlatformCell(
    val tech: CellTech,
    val registered: Boolean,
    val mcc: String,
    val mnc: String,
    val area: Long,
    val cellId: Long,
    val channel: Int?,
    val operator: String?,
    val dbm: Int,
    val timestampMs: Long,
) {
    /**
     * Whether Android gave every part of the identity, for a bench to count. Whether a cell is
     * recorded is the core's to say.
     */
    val fullyIdentified: Boolean
        get() {
            val unknownCell = if (tech == CellTech.NR) Long.MAX_VALUE else UNAVAILABLE.toLong()
            return mcc.isNotEmpty() && mnc.isNotEmpty() && area != 0L && area != UNAVAILABLE.toLong() &&
                cellId != 0L && cellId != unknownCell
        }

    /** Whether [other] is this same cell with the same stamp, as Android's cache gives one again. */
    fun sameHearing(other: PlatformCell): Boolean =
        tech == other.tech && mcc == other.mcc && mnc == other.mnc && area == other.area && cellId == other.cellId &&
            timestampMs == other.timestampMs

    override fun equals(other: Any?): Boolean =
        other is PlatformCell && sameHearing(other) && registered == other.registered && channel == other.channel &&
            operator == other.operator && dbm == other.dbm

    override fun hashCode(): Int = 31 * cellId.hashCode() + timestampMs.hashCode()

    /** Names no network, area, cell or operator, which with a time say where the phone was. */
    override fun toString(): String = "PlatformCell(tech=$tech, registered=$registered, dbm=$dbm, timestampMs=$timestampMs)"
}

/**
 * A cell from the values Android's own cell types hold, which only the platform can make: the
 * mapping is here so a JVM test reaches it. A null [mcc] or [mnc], which Android gives for an
 * unknown one, is empty, and an unavailable [channel] is none. The [area] and [cellId] pass on as
 * they are, unavailable ones included, and an NR cell ID is past an `Int`.
 */
internal fun platformCell(
    tech: CellTech,
    registered: Boolean,
    mcc: String?,
    mnc: String?,
    area: Int,
    cellId: Long,
    channel: Int,
    operator: CharSequence?,
    dbm: Int,
    timestampMs: Long,
): PlatformCell =
    PlatformCell(
        tech = tech,
        registered = registered,
        mcc = mcc.orEmpty(),
        mnc = mnc.orEmpty(),
        area = area.toLong(),
        cellId = cellId,
        channel = channel.takeIf { it != UNAVAILABLE },
        operator = operator?.toString(),
        dbm = dbm,
        timestampMs = timestampMs,
    )

/** Android's `CellInfo.UNAVAILABLE`, its value for an unknown `Int`. */
private const val UNAVAILABLE = Int.MAX_VALUE

/** The binding's `CellFeed`, which a JVM test cannot construct, as the pump writes to it. */
interface CellSink : SourceSink {
    fun push(results: List<CellResult>): SourceTally
}
