package racing.deadbear.wartui.source

import android.Manifest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assumptions.assumeTrue
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.MainActivity
import kotlin.time.Duration.Companion.seconds

/**
 * The scanner on ART, which a JVM test cannot reach: Android's own cell types, which only the
 * platform makes, read into this package's. The emulator's modem is virtual, so its cells name no
 * real network. A failure prints no cell's identity: [PlatformCell] leaves it out.
 *
 * Android gives cells only to an app in the foreground, or one whose location service runs, so the
 * app's activity is up throughout.
 */
@OptIn(ExperimentalTestApi::class)
class AndroidCellScannerTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val scanner = AndroidCellScanner(InstrumentationRegistry.getInstrumentation().targetContext)

    companion object {
        /** Precise location, granted as [AndroidWifiScannerTest] grants it, and for the same reason. */
        @JvmStatic
        @BeforeAll
        fun grantLocation() {
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val name = instrumentation.targetContext.packageName
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_FINE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_COARSE_LOCATION)
        }
    }

    @Test
    fun `android cell scanner gives stamped cells when it asks the modem`() =
        compose.use {
            assumeTrue(scanner.hasCellular, "no cellular radio")
            runBlocking {
                assertEquals("GSM, WCDMA, LTE, NR", scanner.technologies())
                assertEquals(true, withTimeoutOrNull(5.seconds) { scanner.locationEnabled().first() }, "location")
                assertEquals(false, withTimeoutOrNull(5.seconds) { scanner.airplaneMode().first() }, "airplane mode")

                val heard = assertInstanceOf(CellAnswer.Heard::class.java, withTimeout(30.seconds) { scanner.request() })

                assertTrue(heard.cells.isNotEmpty(), "cells")
                assertTrue(heard.cells.any { it.registered }, "a registered cell")
                assertTrue(heard.cells.all { it.timestampMs > 0 }, "stamps")
            }
        }
}
