package racing.deadbear.wartui.terminal

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class TextFitTest {
    /** A font whose character is six tenths of its size wide. */
    private val even = { size: Int -> size * 0.6f }

    @Test
    fun text_fit_picks_largest_size_when_columns_fit() {
        // 1080 px across 58 columns: 18.62 px each, which a size of 31 gives and 32 does not.
        assertEquals(31, TextFit.sizeFor(1080, 20, 40, even))
    }

    @Test
    fun text_fit_picks_smaller_size_when_font_is_wider_at_it() {
        // A font that rounds its width up to a whole pixel fits one size smaller.
        val rounded = { size: Int -> kotlin.math.ceil(size * 0.6f) }

        assertEquals(30, TextFit.sizeFor(1080, 20, 40, rounded))
    }

    @Test
    fun text_fit_holds_maximum_when_screen_is_wide() {
        assertEquals(40, TextFit.sizeFor(2400, 20, 40, even))
    }

    @Test
    fun text_fit_holds_minimum_when_screen_is_narrow() {
        assertEquals(20, TextFit.sizeFor(480, 20, 40, even))
    }

    @Test
    fun text_fit_holds_minimum_when_width_is_unknown() {
        assertEquals(20, TextFit.sizeFor(0, 20, 40, even))
    }
}
