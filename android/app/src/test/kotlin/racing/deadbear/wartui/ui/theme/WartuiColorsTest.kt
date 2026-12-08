package racing.deadbear.wartui.ui.theme

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.ui.kit.Heat
import racing.deadbear.wartui.ui.kit.Tone

class WartuiColorsTest {
    private val colors = WartuiColors.Dark

    @Test
    fun `theme gives a distinct color when asked for each tone`() {
        val toned = Tone.entries.map(colors::tone)
        assertEquals(Tone.entries.size, toned.toSet().size, "tones sharing a color: $toned")
    }

    @Test
    fun `theme gives a distinct color when asked for each heat`() {
        val heated = Heat.entries.map(colors::heat)
        assertEquals(Heat.entries.size, heated.toSet().size, "heats sharing a color: $heated")
    }
}
