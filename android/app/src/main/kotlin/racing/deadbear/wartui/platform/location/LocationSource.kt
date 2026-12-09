package racing.deadbear.wartui.platform.location

import kotlinx.coroutines.flow.Flow
import racing.deadbear.wartui.core.FeedLoss
import racing.deadbear.wartui.core.LocationFix

/**
 * One fix as the platform gave it, in this package's terms rather than Android's, so the pump's
 * rules run in a JVM test.
 *
 * [mslAltitudeM] is height above mean sea level and nothing else: the bridge receiver writes
 * sea level to the same column, and the ellipsoid height differs from it by the geoid separation.
 */
data class PlatformFix(
    val lat: Double,
    val lon: Double,
    val accuracyM: Double?,
    val mslAltitudeM: Double?,
    /** When the fix was taken, on the phone's monotonic clock. */
    val elapsedRealtimeNanos: Long,
    val mock: Boolean,
)

/** What a [LocationSource] reports while its updates run. */
sealed interface SourceEvent {
    data class Fix(
        val fix: PlatformFix,
    ) : SourceEvent

    /** The provider was switched on or off, or read so as the updates started. */
    data class Provider(
        val enabled: Boolean,
    ) : SourceEvent
}

/** The phone's location provider. It names no Android type, so tests mock it. */
interface LocationSource {
    /** Whether the phone has a provider to ask at all. Without one no fix ever comes. */
    val hasProvider: Boolean

    /**
     * The provider's fixes, and its switching on and off, while collected: collecting starts the
     * updates, and cancelling stops them.
     */
    fun updates(): Flow<SourceEvent>
}

/** The binding's `LocationFeed`, which a JVM test cannot construct, as the pump writes to it. */
interface LocationSink {
    fun push(fix: LocationFix)

    fun lost(why: FeedLoss)
}

/**
 * The binding's fix from the platform's. The platform stamps a GNSS fix with satellite time,
 * which may disagree with the phone's clock, so the fix's time is the wall clock now less its age
 * on the monotonic clock, which the feed ages it by.
 */
fun fixOf(
    fix: PlatformFix,
    wallNowMs: Long,
    elapsedNowNanos: Long,
): LocationFix =
    LocationFix(
        lat = fix.lat,
        lon = fix.lon,
        altMsl = fix.mslAltitudeM,
        accuracyM = fix.accuracyM,
        atMs = wallNowMs - (elapsedNowNanos - fix.elapsedRealtimeNanos) / NANOS_PER_MS,
        mock = fix.mock,
    )

private const val NANOS_PER_MS = 1_000_000L
