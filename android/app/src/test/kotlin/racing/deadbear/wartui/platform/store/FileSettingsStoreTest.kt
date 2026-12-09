package racing.deadbear.wartui.platform.store

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir
import racing.deadbear.wartui.core.StoreFailure
import java.io.File

class FileSettingsStoreTest {
    @TempDir
    lateinit var dir: File

    private val file: File get() = File(dir, "wartui.toml")

    @Test
    fun `file settings store returns null when no file exists`() {
        assertNull(FileSettingsStore(file).load())
    }

    @Test
    fun `file settings store gives back text when saved`() {
        val store = FileSettingsStore(file)

        store.save("[device]\nremember = true\n", secret = false)
        store.save("[device]\nremember = false\n", secret = false)

        assertEquals("[device]\nremember = false\n", FileSettingsStore(file).load())
    }

    @Test
    fun `file settings store keeps old text when a save is interrupted`() {
        val store = FileSettingsStore(file)
        store.save("[device]\nremember = true\n", secret = false)
        // Something already stands where the save writes before it moves, so the write fails
        // before the move, as a full disk or a killed process would stop it.
        File(dir, "wartui.toml.tmp").mkdir()

        assertThrows<StoreFailure.Failed> { store.save("[device]\nremember = false\n", secret = false) }

        assertEquals("[device]\nremember = true\n", store.load())
    }
}
