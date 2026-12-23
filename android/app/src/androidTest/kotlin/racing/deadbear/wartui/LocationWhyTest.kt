package racing.deadbear.wartui

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.text.AnnotatedString
import de.mannodermaus.junit5.compose.ComposeContext
import de.mannodermaus.junit5.compose.createComposeExtension
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.RegisterExtension
import racing.deadbear.wartui.ui.kit.boldStringResource
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The location message on Android's own text stack, which the previews' renderer does not stand in
 * for: its one bold word reaches the screen, though the app's font has no bold face of its own.
 */
@OptIn(ExperimentalTestApi::class)
class LocationWhyTest {
    @JvmField
    @RegisterExtension
    val compose = createComposeExtension()

    @Test
    fun `location message draws precise in bold when shown`() =
        compose.use {
            var line = AnnotatedString("")
            setContent {
                WartuiTheme {
                    line = boldStringResource(R.string.location_why)
                    Column {
                        Text(line, Modifier.testTag(BOLD), Color.Black, style = WartuiTheme.type.body)
                        Text(line.text, Modifier.testTag(PLAIN), Color.Black, style = WartuiTheme.type.body)
                    }
                }
            }
            waitForIdle()

            assertEquals(listOf("Precise"), line.spanStyles.map { line.text.substring(it.start, it.end) })
            assertTrue(ink(BOLD) > ink(PLAIN), "bold ${ink(BOLD)}, plain ${ink(PLAIN)}")
        }

    /** How much of the text tagged [tag] is drawn. */
    private fun ComposeContext.ink(tag: String): Double {
        val pixels = onNodeWithTag(tag).captureToImage().toPixelMap()
        var sum = 0.0
        for (y in 0 until pixels.height) for (x in 0 until pixels.width) sum += 1 - pixels[x, y].red
        return sum
    }

    private companion object {
        const val BOLD = "bold"
        const val PLAIN = "plain"
    }
}
