package racing.deadbear.wartui.platform.location

import android.content.Context
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.location.LocationRequest
import android.location.altitude.AltitudeConverter
import android.os.Build
import android.util.Log
import androidx.annotation.RequiresApi
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.asExecutor
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import java.io.IOException

/**
 * [LocationSource] on the platform's `LocationManager`, with no Google Play services library.
 *
 * It asks the fused provider, which Play services back where installed and AOSP or microG
 * elsewhere, and the GPS provider on a phone without one. A Wi-Fi-assisted fused fix places a
 * sighting a satellite-only request would lose, and at a one-second interval the GNSS chip runs
 * either way, so it costs no more battery.
 *
 * Its callbacks run on [io], one at a time: the altitude conversion reads from disk, and fixes
 * handed over out of order would read as stale to the feed.
 */
class AndroidLocationSource(
    private val context: Context,
    io: CoroutineDispatcher,
) : LocationSource {
    private val manager: LocationManager? = context.getSystemService(LocationManager::class.java)

    private val executor = io.limitedParallelism(1).asExecutor()

    /** The fused provider where the phone has one, else GPS, else none. */
    private val provider: String? =
        manager?.allProviders?.let { providers ->
            when {
                LocationManager.FUSED_PROVIDER in providers -> LocationManager.FUSED_PROVIDER
                LocationManager.GPS_PROVIDER in providers -> LocationManager.GPS_PROVIDER
                else -> null
            }
        }

    override val hasProvider: Boolean get() = provider != null

    override fun updates(): Flow<SourceEvent> =
        callbackFlow {
            val manager = manager
            val provider = provider
            if (manager == null || provider == null) {
                close()
                return@callbackFlow
            }
            val listener =
                object : LocationListener {
                    override fun onLocationChanged(location: Location) {
                        trySend(SourceEvent.Fix(platformFix(location)))
                    }

                    override fun onProviderEnabled(provider: String) {
                        trySend(SourceEvent.Provider(enabled = true))
                    }

                    override fun onProviderDisabled(provider: String) {
                        trySend(SourceEvent.Provider(enabled = false))
                    }
                }
            trySend(SourceEvent.Provider(manager.isProviderEnabled(provider)))
            try {
                manager.requestLocationUpdates(provider, REQUEST, executor, listener)
            } catch (e: SecurityException) {
                // Revoked between the gate's read and here. The gate reads it again on resume,
                // and the pump stops for the refusal then.
                Log.w(TAG, "location updates refused", e)
                close()
                return@callbackFlow
            }
            awaitClose { manager.removeUpdates(listener) }
        }

    /** Called on [executor]: the altitude conversion reads from disk. */
    private fun platformFix(location: Location): PlatformFix =
        PlatformFix(
            lat = location.latitude,
            lon = location.longitude,
            accuracyM = if (location.hasAccuracy()) location.accuracy.toDouble() else null,
            mslAltitudeM = mslAltitude(location),
            elapsedRealtimeNanos = location.elapsedRealtimeNanos,
            mock = location.isMock,
        )

    /**
     * Height above mean sea level, API 34 and later only. Below it the platform gives only the
     * ellipsoid height, which is not sea level, so the altitude stays absent.
     */
    private fun mslAltitude(location: Location): Double? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return null
        if (location.hasMslAltitude()) return location.mslAltitudeMeters
        if (!location.hasAltitude()) return null
        return try {
            Geoid.converter.addMslAltitudeToLocation(context, location)
            if (location.hasMslAltitude()) location.mslAltitudeMeters else null
        } catch (e: IOException) {
            Log.w(TAG, "sea-level altitude unconverted", e)
            null
        }
    }

    /**
     * One converter for every fix: it keeps the geoid tiles it has read from disk, which a new one
     * would read again. Loaded on first use, which is only on API 34 and later.
     */
    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private object Geoid {
        val converter = AltitudeConverter()
    }

    private companion object {
        const val TAG = "wartui"
        const val INTERVAL_MS = 1000L

        val REQUEST: LocationRequest =
            LocationRequest
                .Builder(INTERVAL_MS)
                .setQuality(LocationRequest.QUALITY_HIGH_ACCURACY)
                .setMinUpdateDistanceMeters(0f)
                .build()
    }
}
