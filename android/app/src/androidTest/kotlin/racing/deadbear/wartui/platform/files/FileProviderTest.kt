package racing.deadbear.wartui.platform.files

import androidx.core.content.FileProvider
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertThrows
import org.junit.jupiter.api.Test
import java.io.File

/**
 * What the app's FileProvider gives another app a URI for: a share's CSV, and nothing else in the
 * cache, which holds an upload's parts and SQLite's temporary files. A URI names a path alone, so
 * no file is made.
 */
class FileProviderTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private val authority = "${context.packageName}.files"

    private fun uri(file: File) = FileProvider.getUriForFile(context, authority, file)

    @Test
    fun `file provider gives a uri when file is a csv under the shares`() {
        val uri = uri(File(context.cacheDir, "shares/x/wartui-2026-12-06-21-14-07.csv.gz"))

        assertEquals("content://$authority/shares/x/wartui-2026-12-06-21-14-07.csv.gz", uri.toString())
    }

    @Test
    fun `file provider refuses a file when it is elsewhere in the cache`() {
        assertThrows(IllegalArgumentException::class.java) { uri(File(context.cacheDir, "wartui-upload.part")) }
    }
}
