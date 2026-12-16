package racing.deadbear.wartui

import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Test

/**
 * Lives in `testDebug`, so it compiles only into `testDebugUnitTest`: the variant CI tests and a
 * release ships, a debug build. The bench build's tools, the Map tab's zoom readout first, are
 * gated on `BENCH`, so this pins that the release APK never shows them. AGP runs unit tests for
 * the tested build type, debug, alone, and `testDebug` keeps the test there if a bench build ever
 * gets a run of its own.
 */
class BuildConfigTest {
    @Test
    fun `build config carries no bench flag when built for debug`() {
        assertFalse(BuildConfig.BENCH)
    }
}
