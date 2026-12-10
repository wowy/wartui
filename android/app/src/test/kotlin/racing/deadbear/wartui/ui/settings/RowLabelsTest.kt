package racing.deadbear.wartui.ui.settings

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.core.SettingsRow

class RowLabelsTest {
    @Test
    fun `row labels give a label when asked for any row`() {
        val labels = SettingsRow.entries.map { it.label() }

        // The `when` is exhaustive, so every row has a label; no two rows share one.
        assertEquals(SettingsRow.entries.size, labels.toSet().size)
    }
}
