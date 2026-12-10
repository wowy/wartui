package racing.deadbear.wartui.ui.kit

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class FitTest {
    // A monospace face: each character is as wide as the size, so a word's width is its length
    // times the size.
    private val mono = { word: String, size: Float -> (word.length * size).toInt() }

    @Test
    fun `font steps run from the base down by half an sp to the floor`() {
        assertEquals(listOf(14f, 13.5f, 13f, 12.5f, 12f), fontSteps(14f, 12f))
    }

    @Test
    fun `font steps close on the floor when the base is off the half sp grid`() {
        assertEquals(listOf(13.2f, 12.7f, 12.2f, 12f), fontSteps(13.2f, 12f))
    }

    @Test
    fun `button label keeps its full size when every word fits the button`() {
        val sizes = fontSteps(20f, 12f)

        assertEquals(20f, fittedSize(sizes, wordsOf("LATEST CAPTURE"), 140, mono))
    }

    @Test
    fun `button label shrinks when its longest word is wider than the button`() {
        val sizes = fontSteps(20f, 12f)

        // CAPTURE is 7 wide: 133 at 19, 136.5 at 19.5.
        assertEquals(19f, fittedSize(sizes, wordsOf("LATEST CAPTURE"), 135, mono))
    }

    @Test
    fun `button label stops at the floor when no size fits`() {
        val sizes = fontSteps(20f, 12f)

        assertEquals(12f, fittedSize(sizes, wordsOf("LATEST CAPTURE"), 40, mono))
    }

    @Test
    fun `legend labels share the size at which the widest fits its column`() {
        val labels = listOf("0", "1-9", "10-29", "30-79", "80+")

        assertEquals(10f, fittedSize(fontSteps(13f, 4f), labels, 50, mono))
    }

    @Test
    fun `words of a label split on any run of whitespace`() {
        assertEquals(listOf("LATEST", "CAPTURE"), wordsOf("  LATEST \n CAPTURE "))
    }
}
