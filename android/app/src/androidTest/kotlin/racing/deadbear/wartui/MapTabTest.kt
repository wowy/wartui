package racing.deadbear.wartui

import android.Manifest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import kotlinx.coroutines.runBlocking
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.ui.captures.CapturesTags
import racing.deadbear.wartui.ui.map.MapTags
import java.io.File

/**
 * The Map tab on ART, over the shipped binding. Each test turns streets off first, so no tile is
 * requested, and empties the captures directory, so an earlier test's capture decides nothing.
 * No test draws a trail: a simulated scan has no position, and the feed refuses a test provider's
 * mock fixes. None waits on the phone's position either: an emulator may hold a fix or not.
 */
@OptIn(ExperimentalTestApi::class)
class MapTabTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    companion object {
        /** Opening the Map tab asks for location and a scan for notifications, whose dialogs would stand over the app. */
        @JvmStatic
        @BeforeAll
        fun grantLocation() {
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val name = instrumentation.targetContext.packageName
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_FINE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_COARSE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    /** Before the activity starts: the extension launches it as the test runs. */
    @BeforeEach
    fun streetsOffAndNoCaptures() {
        val app = context.applicationContext as WartuiApplication
        runBlocking { app.phonePrefs.update { it.copy(streetsOnMap = false) } }
        File(context.filesDir, "captures").listFiles()?.forEach { it.deleteRecursively() }
    }

    @Test
    fun `map tab shows live map when captures directory is empty`() =
        compose.use {
            openMap()

            waitUntil(DEADLINE_MS) { showsLiveMap() }
        }

    @Test
    fun `map tab returns to live map when it is tapped from another tab`() =
        compose.use {
            startSimulatedScan(context)
            val capture = stopScan(context)
            onNodeWithText(context.getString(R.string.tab_captures)).performClick()
            val row = hasTestTag(CapturesTags.row(capture))
            waitUntil(DEADLINE_MS) { exists(row) }
            onNode(row).performScrollTo().performClick()

            onNodeWithText(context.getString(R.string.captures_map)).performScrollTo().performClick()
            waitUntil(DEADLINE_MS) { exists(liveView) }
            onNode(liveView).assertIsDisplayed()

            onNodeWithText(context.getString(R.string.tab_scan)).performClick()
            waitUntil(DEADLINE_MS) { !exists(recenter) }
            openMap()
            waitUntil(DEADLINE_MS) { showsLiveMap() }
        }

    @Test
    fun `map tab loads grid style when streets are off`() =
        compose.use {
            openMap()

            // The tag is set once the style has loaded: the native library runs and a style draws.
            waitUntil(DEADLINE_MS) { exists(hasTestTag(MapTags.STYLE_GRID)) }
        }

    private val recenter = hasText(context.getString(R.string.map_recenter))

    private val liveView = hasText(context.getString(R.string.map_live_view))

    /** The Map tab is up, its trail's state has arrived, and no saved capture is shown. */
    private fun ComposeContext.showsLiveMap(): Boolean =
        exists(recenter) && !exists(liveView) && !exists(hasText(context.getString(R.string.map_loading)))

    private fun ComposeContext.openMap() {
        // The settings open off the main thread, and the tabs follow them.
        val tab = context.getString(R.string.tab_map)
        waitUntil(DEADLINE_MS) { exists(hasText(tab)) }
        onNodeWithText(tab).performClick()
    }
}
