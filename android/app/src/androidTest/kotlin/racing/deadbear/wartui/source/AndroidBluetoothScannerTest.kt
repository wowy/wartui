package racing.deadbear.wartui.source

import android.Manifest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assumptions.assumeTrue
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.MainActivity
import kotlin.time.Duration.Companion.seconds

/**
 * The scanner on ART, which a JVM test cannot reach: Android builds the filters and takes the
 * scan. The emulator's Bluetooth is a virtual radio that may hear nothing, so no result is asked
 * of it, and an emulator without Bluetooth on skips the scan.
 */
@OptIn(ExperimentalTestApi::class)
class AndroidBluetoothScannerTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val scanner = AndroidBluetoothScanner(InstrumentationRegistry.getInstrumentation().targetContext)

    companion object {
        /** Granted before the activity starts, nothing asks over the app. */
        @JvmStatic
        @BeforeAll
        fun grant() {
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val name = instrumentation.targetContext.packageName
            listOf(
                Manifest.permission.BLUETOOTH_SCAN,
                Manifest.permission.BLUETOOTH_CONNECT,
                Manifest.permission.ACCESS_FINE_LOCATION,
                Manifest.permission.ACCESS_COARSE_LOCATION,
            ).forEach { instrumentation.uiAutomation.grantRuntimePermission(name, it) }
        }
    }

    @Test
    fun `android bluetooth scanner reads its switches when collected`() =
        compose.use {
            runBlocking {
                assertEquals(true, withTimeoutOrNull(5.seconds) { scanner.locationEnabled().first() }, "location")
                assertNotNull(withTimeoutOrNull(5.seconds) { scanner.bluetoothOn().first() }, "bluetooth")
            }
        }

    @Test
    fun `android bluetooth scanner does not fail when a scan is started`() =
        compose.use {
            runBlocking {
                assumeTrue(scanner.hasBluetooth && scanner.bluetoothOn().first(), "the emulator has Bluetooth, and it is on")

                // Android reports a refused scan through its callback, within moments of the start.
                val failed =
                    withTimeoutOrNull(5.seconds) {
                        scanner.scan(BluetoothScanMode.Balanced).filterIsInstance<BluetoothScanEvent.Failed>().firstOrNull()
                    }

                assertNull(failed)
            }
        }
}
