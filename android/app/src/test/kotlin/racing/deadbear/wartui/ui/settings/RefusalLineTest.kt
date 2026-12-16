package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.BrokenRule
import racing.deadbear.wartui.core.SettingsException

class RefusalLineTest {
    @Test
    fun `refusal line says the settings could not be read when the store fails`() {
        assertEquals(
            RefusalLine.Plain(R.string.settings_refused_read),
            refusalLine(SettingsException.Read("wartui.toml")),
        )
    }

    @Test
    fun `refusal line names line and column when the parser gives them`() {
        assertEquals(
            RefusalLine.At(R.string.settings_refused_malformed, "line 4, column 9"),
            refusalLine(SettingsException.Malformed("wartui.toml", "line 4, column 9")),
        )
    }

    @Test
    fun `refusal line says the settings are not valid when the parser names no place`() {
        assertEquals(
            RefusalLine.Plain(R.string.settings_refused_malformed_nowhere),
            refusalLine(SettingsException.Malformed("wartui.toml", null)),
        )
    }

    @Test
    fun `refusal line carries the broken rule when the settings break one`() {
        val rule = BrokenRule.ListedSsid("example-ssid")

        assertEquals(
            RefusalLine.Broken(R.string.settings_refused_invalid, rule),
            refusalLine(SettingsException.Invalid("wartui.toml", rule)),
        )
    }
}
