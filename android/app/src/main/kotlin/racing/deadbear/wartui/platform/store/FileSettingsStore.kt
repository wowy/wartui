package racing.deadbear.wartui.platform.store

import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.SettingsStore
import racing.deadbear.wartui.core.StoreFailure
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * The binding's [SettingsStore] over [file], `wartui.toml` in the app's private storage.
 *
 * It names only `java.io` and `java.nio`, so its tests run on the JVM: `android.util.AtomicFile`
 * would not, since the JVM test's Android stubs throw. `secret` changes nothing here: the file is
 * the app's own, and with the Keystore's store beside it the text never holds a key.
 *
 * A read that fails is logged to [log] here: the binding refuses the settings by their place
 * alone, and keeps no store's words. The line names the step, the file and the exception's class,
 * not its message.
 */
class FileSettingsStore(
    private val file: File,
    private val log: AppLog,
) : SettingsStore {
    override fun load(): String? =
        try {
            file.readText()
        } catch (e: FileNotFoundException) {
            if (file.exists()) throw unread(e) else null
        } catch (e: IOException) {
            throw unread(e)
        }

    override fun save(
        text: String,
        secret: Boolean,
    ) {
        try {
            writeAtomically(file, text.toByteArray())
        } catch (e: IOException) {
            throw failure("writing", e)
        }
    }

    override fun place(): String = file.path

    private fun unread(e: IOException): StoreFailure {
        log.warn("reading ${file.name} failed: ${e::class.simpleName}")
        return failure("reading", e)
    }

    private fun failure(
        doing: String,
        e: IOException,
    ) = StoreFailure.Failed("$doing ${file.name}: ${e.message ?: e::class.simpleName}")
}

/**
 * Replace [file]'s contents with [bytes], whole or not at all: they are written to a file beside
 * it, synced, then moved over it in one step, so a save cut off by a crash or a full disk leaves
 * the old contents.
 */
internal fun writeAtomically(
    file: File,
    bytes: ByteArray,
) {
    val temporary = File(file.parentFile, "${file.name}.tmp")
    FileOutputStream(temporary).use { out ->
        out.write(bytes)
        out.fd.sync()
    }
    Files.move(temporary.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
}
