package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class ExcludedPageTest {
    private val listed = listOf("Example Home", "Example Office")

    @Test
    fun `excluded field clears when ssid was added`() {
        assertTrue(addLanded(listed, listed + "Example Hotspot", "Example Hotspot"))
    }

    @Test
    fun `excluded field keeps text when ssid was refused`() {
        // Already listed: the core refuses it, and the list keeps the one it held.
        assertFalse(addLanded(listed, listed, "Example Office"), "already listed")
        // Over 32 bytes: refused, and the list is as it was.
        val tooLong = "x".repeat(33)
        assertFalse(addLanded(listed, listed, tooLong), "too long")
    }
}
