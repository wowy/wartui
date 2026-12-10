package racing.deadbear.wartui

import android.Manifest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import kotlinx.coroutines.runBlocking
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.ui.map.MapTags
import java.io.File

/** The longest any wait takes: the settings open and the core starts first. */
private const val DEADLINE_MS = 60_000L

/**
 * The Map tab on ART, over the shipped binding. Each test turns streets off first, so no tile is
 * requested, and empties the captures directory, so an earlier test's capture decides nothing.
 * No test draws a trail: a simulated scan has no position, and the feed refuses a test provider's
 * mock fixes.
 */
@OptIn(ExperimentalTestApi::class)
class MapTabTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    companion object {
        /** Opening the Map tab asks for location, whose dialog would stand over the app. */
        @JvmStatic
        @BeforeAll
        fun grantLocation() {
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val name = instrumentation.targetContext.packageName
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_FINE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_COARSE_LOCATION)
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
    fun `map tab shows no capture line when captures directory is empty`() =
        compose.use {
            openMap()

            waitUntil(DEADLINE_MS) { exists(hasText(context.getString(R.string.map_no_capture))) }
        }

    @Test
    fun `map tab loads grid style when streets are off`() =
        compose.use {
            openMap()

            // The tag is set once the style has loaded: the native library runs and a style draws.
            waitUntil(DEADLINE_MS) { exists(hasTestTag(MapTags.STYLE_GRID)) }
        }

    private fun ComposeContext.openMap() {
        // The settings open off the main thread, and the tabs follow them.
        val tab = context.getString(R.string.tab_map)
        waitUntil(DEADLINE_MS) { exists(hasText(tab)) }
        onNodeWithText(tab).performClick()
    }
}

private fun ComposeContext.exists(matcher: SemanticsMatcher): Boolean = onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()
