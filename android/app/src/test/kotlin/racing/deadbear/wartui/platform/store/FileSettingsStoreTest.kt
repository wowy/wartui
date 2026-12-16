package racing.deadbear.wartui.platform.store

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.api.io.TempDir
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.verify
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.StoreFailure
import java.io.File

@ExtendWith(MockitoExtension::class)
class FileSettingsStoreTest {
    @Mock private lateinit var log: AppLog

    @TempDir
    lateinit var dir: File

    private val file: File get() = File(dir, "wartui.toml")

    @Test
    fun `file settings store returns null when no file exists`() {
        assertNull(FileSettingsStore(file, log).load())
    }

    @Test
    fun `file settings store gives back text when saved`() {
        val store = FileSettingsStore(file, log)

        store.save("[device]\nremember = true\n", secret = false)
        store.save("[device]\nremember = false\n", secret = false)

        assertEquals("[device]\nremember = false\n", FileSettingsStore(file, log).load())
    }

    @Test
    fun `file settings store keeps old text when a save is interrupted`() {
        val store = FileSettingsStore(file, log)
        store.save("[device]\nremember = true\n", secret = false)
        // Something already stands where the save writes before it moves, so the write fails
        // before the move, as a full disk or a killed process would stop it.
        File(dir, "wartui.toml.tmp").mkdir()

        assertThrows<StoreFailure.Failed> { store.save("[device]\nremember = false\n", secret = false) }

        assertEquals("[device]\nremember = true\n", store.load())
    }

    @Test
    fun `file settings store logs step file and exception class when a read fails`() {
        // A directory where the file belongs: it exists, and reading it fails.
        file.mkdir()

        assertThrows<StoreFailure.Failed> { FileSettingsStore(file, log).load() }

        verify(log).warn("reading wartui.toml failed: FileNotFoundException")
    }
}
