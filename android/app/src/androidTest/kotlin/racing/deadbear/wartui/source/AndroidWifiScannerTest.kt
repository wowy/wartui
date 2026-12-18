package racing.deadbear.wartui.source

import android.Manifest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.yield
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.MainActivity
import kotlin.time.Duration.Companion.seconds

/**
 * The scanner on ART, which a JVM test cannot reach: Android's broadcasts reach its receivers,
 * which are not exported, and a scan's results come back. The emulator's Wi-Fi is a virtual
 * radio, so its results name no real network.
 *
 * Android hands scan results only to an app in the foreground, or one whose location service
 * runs, so the app's activity is up throughout.
 */
@OptIn(ExperimentalTestApi::class)
class AndroidWifiScannerTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val scanner = AndroidWifiScanner(InstrumentationRegistry.getInstrumentation().targetContext)

    companion object {
        /**
         * Precise location is what lets Android hand the app scan results, granted with
         * approximate as the app asks for both. Granted before the activity starts, nothing asks
         * over the app.
         */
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
    fun `android wifi scanner hears scan results when a scan is started`() =
        compose.use {
            runBlocking {
                assertTrue(scanner.hasWifi)
                assertTrue(scanner.bands().startsWith("2.4"), scanner.bands())
                assertEquals(true, withTimeoutOrNull(5.seconds) { scanner.locationEnabled().first() }, "location")
                // Sticky, so its value comes as the receiver registers.
                assertEquals(true, withTimeoutOrNull(5.seconds) { scanner.scanAvailable().first() }, "scan available")

                val done = async { withTimeout(30.seconds) { scanner.scanDone().first() } }
                // Let the receiver register before the scan starts.
                repeat(10) { yield() }
                assertTrue(scanner.startScan(), "scan started")

                assertTrue(done.await(), "results updated")
                // What the emulator's virtual radio heard.
                assertTrue(scanner.results().isNotEmpty())
            }
        }
}
