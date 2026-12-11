package racing.deadbear.wartui

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension

/**
 * The licenses page on ART. Its Rust notices are an asset of the core's AAR, so finding a Rust
 * crate on the page shows the asset reached the APK, and scrolling to it shows the lazy list reaches
 * the end of thousands of lines.
 */
@OptIn(ExperimentalTestApi::class)
class LicensesTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<MainActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun `licenses page lists rust crates and hand kept entries when opened from settings`() =
        compose.use {
            openSettings()
            onNodeWithText(context.getString(R.string.about_licenses)).performScrollTo().performClick()
            // The files are read off the main thread; the hand-kept file's second block is the
            // first in the list.
            waitUntil(DEADLINE_MS) { exists(hasText(INTRO, substring = true)) }

            val list = onNode(hasScrollToNodeAction())
            list.performScrollToNode(hasText(RUST_CRATE, substring = true))
            onNodeWithText(RUST_CRATE, substring = true).assertIsDisplayed()
            list.performScrollToNode(hasText(HAND_KEPT, substring = true))
            onNodeWithText(HAND_KEPT, substring = true).assertIsDisplayed()

            val back = context.getString(R.string.settings_back)
            list.performScrollToNode(hasText(back))
            onNodeWithText(back).performClick()
            waitUntil(DEADLINE_MS) { exists(hasText(context.getString(R.string.about_licenses))) }
            onNodeWithText(context.getString(R.string.about_licenses)).performScrollTo().assertIsDisplayed()
        }

    private fun ComposeContext.openSettings() {
        // The settings open off the main thread, and the tabs follow them.
        val tab = context.getString(R.string.tab_settings)
        waitUntil(DEADLINE_MS) { exists(hasText(tab)) }
        onNodeWithText(tab).performClick()
    }

    private companion object {
        const val INTRO = "Wartui is built on the open-source work below"
        const val RUST_CRATE = "uniffi"
        const val HAND_KEPT = "Public Suffix List, bundled in OkHttp"
    }
}
