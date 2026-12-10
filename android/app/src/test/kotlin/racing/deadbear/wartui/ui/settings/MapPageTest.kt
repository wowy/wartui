package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class MapPageTest {
    private val mib = 1024L * 1024

    @Test
    fun `map page rounds saved size to the nearest tenth of a megabyte`() {
        assertEquals(124L, savedTenths(12 * mib + 4 * mib / 10))
        assertEquals(1L, savedTenths(mib / 20 + 1))
    }

    @Test
    fun `map page reads saved size as none when it is under half a tenth`() {
        // The emptied database keeps its schema, a few pages, which reads as 0 MB rather than 0.0.
        assertEquals(0L, savedTenths(0))
        assertEquals(0L, savedTenths(mib / 20))
    }
}
