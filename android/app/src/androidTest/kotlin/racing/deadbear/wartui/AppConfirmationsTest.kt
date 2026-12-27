package racing.deadbear.wartui

import android.Manifest
import android.content.Intent
import androidx.annotation.StringRes
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.ViewModelProvider
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.StreetsArea
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.service.ACTION_OPEN_SCAN
import racing.deadbear.wartui.ui.settings.SettingsViewModel

/**
 * The Settings pages' confirmations on ART, in the app's frame, over the shipped binding: one left
 * up survives the activity's recreation, as the phone turning does, and closes with its page. BACK
 * only closes the sheet, so a notification's tap is what leaves a page with one up.
 *
 * No test answers yes, and none asks a site for anything: streets and territories are off, and the
 * only key saved is an invented WiGLE name, which is cleared after each test, since the app core
 * and its keys outlive it.
 */
@OptIn(ExperimentalTestApi::class)
class AppConfirmationsTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()

    private val context = instrumentation.targetContext

    private val app = context.applicationContext as WartuiApplication

    companion object {
        /** An earlier test's simulator may still be up, and the system's dialogs would stand over the app. */
        @JvmStatic
        @BeforeAll
        fun grantPermissions() {
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val name = instrumentation.targetContext.packageName
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_FINE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.ACCESS_COARSE_LOCATION)
            instrumentation.uiAutomation.grantRuntimePermission(name, Manifest.permission.POST_NOTIFICATIONS)
        }

        /** Invented. */
        private const val WIGLE_NAME = "AIDinventedforthistest"

        /** Fewer frames than the navigation's fade takes, about 700 ms. */
        private const val FADE_FRAMES = 20
    }

    /** Before the activity starts: the extension launches it as the test runs. */
    @BeforeEach
    fun streetsAndTerritoriesOff() =
        runBlocking {
            app.phonePrefs.update { it.copy(streetsOnMap = false, territoriesShown = false) }
        }

    @AfterEach
    fun clearWigleName() {
        setWigleName("")
    }

    @Test
    fun `api keys page keeps clear confirmation when activity is recreated`() {
        val saved = setWigleName(WIGLE_NAME)
        compose.use {
            openPage(keysRow, keysPage)
            askClear()

            compose.scenario.recreate()

            waitUntil(DEADLINE_MS) { exists(keysPage) }
            onNode(clearConfirm).assertIsDisplayed()
            assertEquals(saved, savedWigleName())
        }
    }

    @Test
    fun `api keys page closes clear confirmation when page is left`() {
        val saved = setWigleName(WIGLE_NAME)
        compose.use {
            openPage(keysRow, keysPage)
            askClear()

            leaveByNotification(keysPage)
            openPage(keysRow, keysPage)

            onNode(clearConfirm).assertDoesNotExist()
            assertEquals(saved, savedWigleName())
        }
    }

    @Test
    fun `api keys page closes clear confirmation when activity is recreated while page fades out`() {
        setWigleName(WIGLE_NAME)
        compose.use {
            openPage(keysRow, keysPage)
            askClear()

            // Held, the clock stops the fade partway: the page has left, and is still composed.
            mainClock.autoAdvance = false
            tapNotification()
            var frames = 0
            while (!exists(scanTab) && frames++ < FADE_FRAMES) mainClock.advanceTimeByFrame()
            onNode(scanTab).assertExists()
            onNode(keysPage).assertExists()
            compose.scenario.recreate()
            mainClock.autoAdvance = true

            waitUntil(DEADLINE_MS) { exists(scanTab) && !exists(keysPage) }
            openPage(keysRow, keysPage)
            onNode(clearConfirm).assertDoesNotExist()
        }
    }

    @Test
    fun `map page keeps remove confirmation when activity is recreated`() =
        compose.use {
            openPage(mapRow, mapPage)
            askRemove()

            compose.scenario.recreate()

            waitUntil(DEADLINE_MS) { exists(mapPage) }
            onNode(removeConfirm).assertIsDisplayed()
        }

    @Test
    fun `map page closes remove confirmation when page is left`() =
        compose.use {
            openPage(mapRow, mapPage)
            askRemove()

            leaveByNotification(mapPage)
            openPage(mapRow, mapPage)

            onNode(removeConfirm).assertDoesNotExist()
        }

    // A page's title may be its row's words, so a row is told by its tap, and a page by a line only it holds.
    private val keysRow = text(R.string.settings_api_keys) and hasClickAction()
    private val keysPage = text(R.string.keys_line)
    private val mapRow = text(R.string.settings_map) and hasClickAction()
    private val mapPage = text(R.string.map_cache_summary)

    /** The Scan tab, while it is the one shown. */
    private val scanTab = text(R.string.tab_scan) and isSelected()

    private val clearConfirm = hasText(context.getString(R.string.keys_clear_confirm, context.getString(R.string.keys_wigle_name)))
    private val removeConfirm = text(R.string.map_streets_remove_confirm)

    private fun text(
        @StringRes id: Int,
    ) = hasText(context.getString(id))

    /** Opens the Settings tab, then the [page] behind its [row] unless the tab came back on it. */
    private fun ComposeContext.openPage(
        row: SemanticsMatcher,
        page: SemanticsMatcher,
    ) {
        val tab = text(R.string.tab_settings) and hasClickAction()
        // The settings open off the main thread, and the tabs follow them.
        waitUntil(DEADLINE_MS) { exists(tab) }
        onNode(tab).performClick()
        waitUntil(DEADLINE_MS) { exists(page) || exists(row) }
        if (!exists(page)) onNode(row).performScrollTo().performClick()
        waitUntil(DEADLINE_MS) { exists(page) }
        waitForIdle()
    }

    /** Taps the WiGLE name's CLEAR. Each key has one, in the order of [KeyName]. */
    private fun ComposeContext.askClear() {
        onAllNodesWithText(context.getString(R.string.keys_clear))[KeyName.WIGLE_NAME.ordinal].performScrollTo().performClick()
        waitUntil(DEADLINE_MS) { exists(clearConfirm) }
        onNode(clearConfirm).assertIsDisplayed()
    }

    /** Asks to remove an invented area, as its REMOVE does: a real one would need a download. */
    private fun ComposeContext.askRemove() {
        val area = StreetsArea(id = 1u, line = TextLine("an invented area", Tone.TEXT))
        compose.scenario.onActivity { ViewModelProvider(it)[SettingsViewModel::class].askRemove(area) }
        waitUntil(DEADLINE_MS) { exists(removeConfirm) }
        onNode(removeConfirm).assertIsDisplayed()
    }

    /** Taps the capture's notification, and waits until the Scan tab is up and [page] is gone. */
    private fun ComposeContext.leaveByNotification(page: SemanticsMatcher) {
        tapNotification()
        waitUntil(DEADLINE_MS) { exists(scanTab) && !exists(page) }
        waitForIdle()
    }

    /** Taps the capture's notification, which opens the Scan tab. */
    private fun tapNotification() {
        val tap = Intent(context, MainActivity::class.java).setAction(ACTION_OPEN_SCAN)
        compose.scenario.onActivity {
            val launched = it.intent
            instrumentation.callActivityOnNewIntent(it, tap)
            // The scenario knows its activity by the intent that launched it, and cannot close it under another.
            it.intent = launched
        }
    }

    /** Saves the WiGLE name as [name], or clears it when empty, and returns its mask once the core shows it. */
    private fun setWigleName(name: String): String? =
        runBlocking {
            withTimeout(DEADLINE_MS) {
                val core = app.settings.opened()
                core.send(WartuiIntent.Settings(SettingsIntent.SetKey(KeyName.WIGLE_NAME, name)))
                core.models.first { (it.settings.keys.wigleName == null) == name.isEmpty() }
                core.wigleName()
            }
        }

    private fun savedWigleName(): String? = runBlocking { app.settings.opened().wigleName() }

    private fun AppCore.wigleName(): String? = models.value.settings.keys.wigleName
}
