package racing.deadbear.wartui.platform.location

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test

class LocationFixTest {
    /** A fix mid-ocean, taken 5 s after the phone booted. */
    private val fix =
        PlatformFix(
            lat = 10.0,
            lon = -40.0,
            accuracyM = 12.0,
            mslAltitudeM = 31.5,
            elapsedRealtimeNanos = 5_000_000_000L,
            mock = false,
        )

    @Test
    fun `location fix takes time from age when platform stamps satellite time`() {
        // 2.5 s later on the monotonic clock: the fix is 2.5 s old, whatever its satellite stamp.
        val located = fixOf(fix, wallNowMs = 1_700_000_010_000L, elapsedNowNanos = 7_500_000_000L)

        assertEquals(1_700_000_007_500L, located.atMs)
        assertEquals(10.0, located.lat)
        assertEquals(-40.0, located.lon)
        assertEquals(12.0, located.accuracyM)
        assertEquals(31.5, located.altMsl)
    }

    @Test
    fun `location fix leaves altitude out when source gives none`() {
        val located = fixOf(fix.copy(mslAltitudeM = null), wallNowMs = 1_700_000_010_000L, elapsedNowNanos = 5_000_000_000L)

        assertNull(located.altMsl)
    }

    @Test
    fun `location fix carries mock flag when platform marks it`() {
        val located = fixOf(fix.copy(mock = true), wallNowMs = 1_700_000_010_000L, elapsedNowNanos = 5_000_000_000L)

        // The feed refuses it; the adapter only passes the platform's word on.
        assertEquals(true, located.mock)
    }
}
