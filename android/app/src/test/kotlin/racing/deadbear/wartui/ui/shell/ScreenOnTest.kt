package racing.deadbear.wartui.ui.shell

import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.platform.prefs.PhonePrefsState

class ScreenOnTest {
    @Test
    fun `screen stays on when scanning and switch is on`() {
        assertTrue(screenStaysOn(keepAlive = true, prefs = PhonePrefsState(keepScreenOn = true)))
    }

    @Test
    fun `screen may sleep when capture stops`() {
        assertFalse(screenStaysOn(keepAlive = false, prefs = PhonePrefsState(keepScreenOn = true)))
    }

    @Test
    fun `screen may sleep when switch is off`() {
        assertFalse(screenStaysOn(keepAlive = true, prefs = PhonePrefsState(keepScreenOn = false)))
    }

    @Test
    fun `screen may sleep when preferences are unread`() {
        assertFalse(screenStaysOn(keepAlive = true, prefs = null))
    }
}
