package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test

class BenchCameraTest {
    private val place = BenchExtras(lat = 1.5f, lon = -2.5f, zoom = 7f)
    private val jump = CameraTarget.Jump(LatLon(1.5, -2.5), 7.0)

    @Test
    fun `bench camera jumps the camera at once when lat lon and zoom are given`() {
        assertEquals(BenchCamera(jump, overlay = null), benchCamera(true, place))
    }

    @Test
    fun `bench camera sweeps from the current camera when only to zoom and ms are given`() {
        val sweep = BenchExtras(toZoom = 10f, ms = 3000L)

        assertEquals(
            BenchCamera(CameraTarget.Sweep(from = null, toZoom = 10.0, durationMs = 3000), overlay = null),
            benchCamera(true, sweep),
        )
    }

    @Test
    fun `bench camera sweeps from the placed camera when both are given`() {
        val both = place.copy(toZoom = 10f, ms = 3000L)

        assertEquals(
            BenchCamera(CameraTarget.Sweep(from = jump, toZoom = 10.0, durationMs = 3000), overlay = null),
            benchCamera(true, both),
        )
    }

    @Test
    fun `bench camera sets the overlay alone when only overlay is given`() {
        assertEquals(BenchCamera(move = null, overlay = false), benchCamera(true, BenchExtras(overlay = false)))
    }

    @Test
    fun `bench camera keeps the overlay and the place when the sweep has no duration`() {
        val partial = place.copy(toZoom = 10f, overlay = true)

        assertEquals(BenchCamera(jump, overlay = true), benchCamera(true, partial))
    }

    @Test
    fun `bench camera places nothing when the zoom is missing`() {
        assertNull(benchCamera(true, BenchExtras(lat = 1.5f, lon = -2.5f)))
    }

    @Test
    fun `bench camera places nothing when the latitude is out of range`() {
        assertNull(benchCamera(true, place.copy(lat = 91f)))
    }

    @Test
    fun `bench camera sweeps nothing when the duration is not positive`() {
        assertNull(benchCamera(true, BenchExtras(toZoom = 10f, ms = 0L)))
    }

    @Test
    fun `bench camera asks nothing when no extra is given`() {
        assertNull(benchCamera(true, BenchExtras()))
    }

    @Test
    fun `bench camera ignores every extra when the bench is off`() {
        assertNull(benchCamera(false, place.copy(toZoom = 10f, ms = 3000L, overlay = true)))
    }
}
