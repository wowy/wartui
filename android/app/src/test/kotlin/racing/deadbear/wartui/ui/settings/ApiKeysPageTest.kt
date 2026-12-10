package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class ApiKeysPageTest {
    @Test
    fun `key field clears when masked key changes`() {
        assertTrue(keyLanded(null, "abc••••••456"), "first key")
        assertTrue(keyLanded("abc••••••456", "def••••••789"), "replaced key")
    }

    @Test
    fun `key field keeps text when masked key is unchanged`() {
        // A failed save leaves the mask as it was.
        assertFalse(keyLanded(null, null), "no key saved")
        assertFalse(keyLanded("abc••••••456", "abc••••••456"), "same key saved")
    }
}
