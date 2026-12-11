package racing.deadbear.wartui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.withKeyDown
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createComposeExtension
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.ui.settings.ApiKeysPage
import racing.deadbear.wartui.ui.settings.ExcludedPage
import racing.deadbear.wartui.ui.settings.KeysActions
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The Settings pages' fields on ART, typed into by touch. Each test composes a page alone and
 * plays the app core itself: it holds the page's inputs and changes them, or does not, as the core
 * would answer. The SSIDs and the key are invented.
 */
@OptIn(ExperimentalTestApi::class)
class SettingsFieldsTest {
    @JvmField
    @RegisterExtension
    val compose = createComposeExtension()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private var excluded by mutableStateOf(emptyList<String>())
    private var keys by mutableStateOf(KeysShown(wdgwars = null, wigleName = null, wigleToken = null))
    private val added = mutableListOf<String>()
    private val set = mutableListOf<Pair<KeyName, String>>()

    @Test
    fun `excluded field clears once the ssid is listed`() =
        compose.use {
            showExcluded()
            field().performTextInput(SSID)
            onNodeWithText(context.getString(R.string.excluded_add)).performClick()
            runOnIdle {
                assertEquals(listOf(SSID), added)
                excluded = listOf(SSID)
            }

            waitForIdle()
            assertEquals("", field().editableText())
        }

    @Test
    fun `excluded field keeps a refused ssid`() =
        compose.use {
            showExcluded()
            field().performTextInput(SSID)
            // The core refuses it: the list stays as it was.
            onNodeWithText(context.getString(R.string.excluded_add)).performClick()

            waitForIdle()
            assertEquals(listOf(SSID), added)
            assertEquals(SSID, field().editableText())
        }

    @Test
    fun `excluded field keeps text typed after add`() =
        compose.use {
            showExcluded()
            field().performTextInput(SSID)
            onNodeWithText(context.getString(R.string.excluded_add)).performClick()
            // Typed before the core's answer lands.
            field().performTextInput(" 2")
            runOnIdle { excluded = listOf(SSID) }

            waitForIdle()
            assertEquals("$SSID 2", field().editableText())
        }

    @Test
    fun `key field is a password node that never shows the typed key`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)

            waitForIdle()
            assertTrue(field().fetchSemanticsNode().config.contains(SemanticsProperties.Password))
            // Every character is a bullet from the first keystroke, and no node holds the key.
            assertEquals("•".repeat(KEY.length), field().editableText())
            onAllNodes(hasText(KEY, substring = true), useUnmergedTree = true).assertCountEquals(0)
        }

    @Test
    fun `key field clears once the mask changes`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performClick()
            runOnIdle {
                assertEquals(listOf(KeyName.WDGWARS to KEY), set)
                keys = keys.copy(wdgwars = MASK)
            }

            waitForIdle()
            assertEquals("", field().editableText())
        }

    @Test
    fun `key field stays empty when undo follows a landed set`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performClick()
            runOnIdle { keys = keys.copy(wdgwars = MASK) }
            waitForIdle()
            assertEquals("", field().editableText())

            // A hardware keyboard's undo must not bring the saved key back into the field.
            field().performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.Z) } }

            waitForIdle()
            assertEquals("", field().editableText())
        }

    @Test
    fun `key field keeps text when the mask is unchanged`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            // The save fails: the mask stays as it was.
            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performClick()

            waitForIdle()
            assertEquals(listOf(KeyName.WDGWARS to KEY), set)
            assertEquals(KEY.length, field().editableText().length)
        }

    private fun ComposeContext.showExcluded() =
        setContent {
            WartuiTheme {
                ExcludedPage(excluded = excluded, refusal = null, onAdd = { added += it }, onRemove = {}, onBack = {})
            }
        }

    private fun ComposeContext.showKeys() =
        setContent {
            WartuiTheme {
                ApiKeysPage(
                    keys = keys,
                    clearConfirm = null,
                    actions =
                        KeysActions(
                            onSet = { name, text -> set += name to text },
                            onAskClear = {},
                            onConfirmClear = {},
                            onCancelClear = {},
                        ),
                    onBack = {},
                )
            }
        }

    /** The page's first field: the excluded SSID's, or the WDGWars key's. */
    private fun ComposeContext.field(): SemanticsNodeInteraction = onAllNodes(hasSetTextAction())[0]

    private fun SemanticsNodeInteraction.editableText(): String = fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    private companion object {
        const val SSID = "Example Cafe"
        const val KEY = "not-a-real-key-0000"
        const val MASK = "not••••••000"
    }
}
