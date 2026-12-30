package racing.deadbear.wartui

import android.content.res.Configuration
import android.os.Bundle
import android.os.Parcel
import android.provider.Settings
import android.view.WindowInsets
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
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.withKeyDown
import androidx.test.platform.app.InstrumentationRegistry
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createAndroidComposeExtension
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assumptions.assumeTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.ui.settings.ApiKeysPage
import racing.deadbear.wartui.ui.settings.ExcludedPage
import racing.deadbear.wartui.ui.settings.KeysActions
import racing.deadbear.wartui.ui.settings.NoExcludedActions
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
            undo()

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
    fun `key fields lose focus when set is tapped`() =
        compose.use {
            showKeys()
            KeyName.entries.forEach { name ->
                val field = onAllNodes(hasSetTextAction())[name.ordinal]
                field.performScrollTo().performTextInput(KEY)
                field.assertIsFocused()

                onAllNodesWithText(context.getString(R.string.keys_set))[name.ordinal].performScrollTo().performClick()

                field.assertIsNotFocused()
                runOnIdle { assertEquals(name to KEY, set.last()) }
            }
        }

    @Test
    fun `keyboard goes away when set is tapped`() {
        assumeTrue(showsKeyboard(), "Android shows no keyboard on screen beside a hardware one")
        compose.use {
            showKeys()
            field().performTextInput(KEY)
            waitUntil("the keyboard shows", KEYBOARD_MS) { keyboardShown() }

            onAllNodesWithText(context.getString(R.string.keys_set)).onFirst().performScrollTo().performClick()

            waitUntil("the keyboard goes away", KEYBOARD_MS) { !keyboardShown() }
        }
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

            undo()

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
                ExcludedPage(
                    excluded = excluded,
                    refusal = null,
                    lock = null,
                    newConfirm = null,
                    actions = NoExcludedActions.copy(onAdd = { added += it }),
                    onBack = {},
                )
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

    /**
     * A hardware keyboard's undo in the page's first field. SET leaves the field unfocused, where it
     * hears no key, so it is focused first.
     */
    private fun ComposeContext.undo() {
        field().requestFocus().assertIsFocused()
        field().performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.Z) } }
    }

    /** Whether the keyboard on screen is up, by the window's insets. */
    private fun keyboardShown(): Boolean {
        var shown = false
        compose.scenario.onActivity {
            shown =
                it.window.decorView.rootWindowInsets
                    .isVisible(WindowInsets.Type.ime())
        }
        return shown
    }

    /** Whether Android shows its keyboard on screen here: beside a hardware one, only while a setting says so. */
    private fun showsKeyboard(): Boolean =
        context.resources.configuration.keyboard == Configuration.KEYBOARD_NOKEYS ||
            Settings.Secure.getInt(context.contentResolver, "show_ime_with_hard_keyboard", 0) == 1

    private fun SemanticsNodeInteraction.editableText(): String = fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    private companion object {
        const val SSID = "Example Cafe"
        const val KEY = "not-a-real-key-0000"
        const val MASK = "not••••••000"

        /** The longest the keyboard takes to come or go. A test ends at a minute, so well under it. */
        const val KEYBOARD_MS = 10_000L
    }
}
