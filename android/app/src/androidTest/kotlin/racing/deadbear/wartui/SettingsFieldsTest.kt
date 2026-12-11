package racing.deadbear.wartui

import android.os.Bundle
import android.os.Parcel
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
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
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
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
 * would answer. A test recreates the activity, as the phone turning does, to check what a field
 * keeps across it and that no key reaches the saved-state Bundle. The SSIDs and the key are
 * invented.
 */
@OptIn(ExperimentalTestApi::class)
class SettingsFieldsTest {
    @JvmField
    @RegisterExtension
    val compose = createAndroidComposeExtension<ComponentActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private var excluded by mutableStateOf(emptyList<String>())
    private var keys by mutableStateOf(KeysShown(wdgwars = null, wigleName = null, wigleToken = null))
    private val added = mutableListOf<String>()
    private val set = mutableListOf<Pair<KeyName, String>>()

    /** The page on show, set again on the activity that a recreation brings. */
    private var page: @Composable () -> Unit = {}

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

    @Test
    fun `excluded field clears when recreated between add and the list update`() =
        compose.use {
            showExcluded()
            field().performTextInput(SSID)
            onNodeWithText(context.getString(R.string.excluded_add)).performClick()
            recreate()
            runOnIdle {
                assertEquals(listOf(SSID), added)
                excluded = listOf(SSID)
            }

            waitForIdle()
            assertEquals("", field().editableText())
        }

    @Test
    fun `excluded field keeps a partial ssid across recreation`() =
        compose.use {
            showExcluded()
            field().performTextInput(SSID)
            recreate()

            assertEquals(SSID, field().editableText())
        }

    @Test
    fun `excluded field keeps text typed after add across recreation`() =
        compose.use {
            showExcluded()
            field().performTextInput(SSID)
            onNodeWithText(context.getString(R.string.excluded_add)).performClick()
            field().performTextInput(" 2")
            recreate()
            runOnIdle { excluded = listOf(SSID) }

            waitForIdle()
            assertEquals("$SSID 2", field().editableText())
        }

    @Test
    fun `key field keeps a masked draft across recreation`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            recreate()

            assertTrue(field().fetchSemanticsNode().config.contains(SemanticsProperties.Password))
            assertEquals("•".repeat(KEY.length), field().editableText())
            onAllNodes(hasText(KEY, substring = true), useUnmergedTree = true).assertCountEquals(0)
            // SET sends the draft itself, not only as many bullets.
            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performClick()
            runOnIdle { assertEquals(listOf(KeyName.WDGWARS to KEY), set) }
        }

    @Test
    fun `key field clears with no undo when recreated between set and the mask change`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performClick()
            recreate()
            runOnIdle { keys = keys.copy(wdgwars = MASK) }
            waitForIdle()
            assertEquals("", field().editableText())

            field().performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.Z) } }

            waitForIdle()
            assertEquals("", field().editableText())
        }

    @Test
    fun `key field keeps text typed after set across recreation`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performClick()
            field().performTextInput("1")
            recreate()
            runOnIdle { keys = keys.copy(wdgwars = MASK) }

            waitForIdle()
            assertEquals(KEY.length + 1, field().editableText().length)
        }

    @Test
    fun `saved state holds no draft key`() =
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            // A SET waiting on the mask holds the key too.
            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performClick()
            waitForIdle()

            assertFalse(savedStateHolds(KEY))
        }

    @Test
    fun `saved state holds a typed ssid`() =
        compose.use {
            // The check above would pass on a Bundle it cannot read: an SSID, which is saved, shows
            // that it reads it.
            showExcluded()
            field().performTextInput(SSID)
            waitForIdle()

            assertTrue(savedStateHolds(SSID))
        }

    private fun ComposeContext.showExcluded() =
        show {
            WartuiTheme {
                ExcludedPage(excluded = excluded, refusal = null, onAdd = { added += it }, onRemove = {}, onBack = {})
            }
        }

    private fun ComposeContext.showKeys() =
        show {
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

    private fun ComposeContext.show(content: @Composable () -> Unit) {
        page = content
        setContent(page)
    }

    /**
     * Recreates the activity, as the phone turning does, and shows the same page on the new one.
     * The same lambda composes it, so `retain` finds its values at the same place.
     */
    private fun ComposeContext.recreate() {
        compose.scenario.recreate()
        compose.scenario.onActivity { it.setContent(content = page) }
        waitForIdle()
    }

    /**
     * Whether the Bundle the activity saves as Android stops it holds [text], in either encoding a
     * Parcel writes a string in.
     */
    private fun savedStateHolds(text: String): Boolean {
        val bundle = Bundle()
        compose.scenario.onActivity { InstrumentationRegistry.getInstrumentation().callActivityOnSaveInstanceState(it, bundle) }
        val parcel = Parcel.obtain()
        val bytes =
            try {
                parcel.writeBundle(bundle)
                parcel.marshall()
            } finally {
                parcel.recycle()
            }
        return listOf(Charsets.UTF_16LE, Charsets.UTF_8).any { bytes.contains(text.toByteArray(it)) }
    }

    private fun ByteArray.contains(part: ByteArray): Boolean =
        (0..size - part.size).any { at -> part.indices.all { this[at + it] == part[it] } }

    /** The page's first field: the excluded SSID's, or the WDGWars key's. */
    private fun ComposeContext.field(): SemanticsNodeInteraction = onAllNodes(hasSetTextAction())[0]

    private fun SemanticsNodeInteraction.editableText(): String = fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    private companion object {
        const val SSID = "Example Cafe"
        const val KEY = "not-a-real-key-0000"
        const val MASK = "not••••••000"
    }
}
