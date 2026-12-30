package racing.deadbear.wartui.platform.store

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.SecretStore
import racing.deadbear.wartui.core.StoreFailure
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.IOException
import java.nio.BufferUnderflowException
import java.nio.ByteBuffer
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The binding's [SecretStore]: each API key sealed with an AES-GCM key the Android Keystore holds,
 * and kept as ciphertext in a file of its own, named by its key, in [dir], the app's private
 * storage. So a file that cannot be opened costs that API key alone.
 *
 * The sealing key, under [alias], never leaves the Keystore, and no API key is logged or written
 * anywhere else. A file whose sealing key is gone, as after the Keystore was cleared, fails to load
 * rather than reading as no key: the app core then says which key to set again.
 *
 * The Keystore also fails with unchecked exceptions, `ProviderException` and
 * `IllegalStateException` among them. Each is a [StoreFailure] too: [get] runs as the settings
 * open at launch, and one escaping would crash the app on every launch.
 *
 * Every failure's detail is the step and the exception's class, never its message. The binding
 * logs a failed save's detail, an exception's message is unvetted, and this store holds the keys,
 * which no log may carry. The binding drops a failed [get]'s detail, so [get] logs its failure
 * to [log] here, as the step, the file and the class.
 *
 * A file is the IV's length, the IV, then the ciphertext with its tag.
 */
class KeystoreSecretStore(
    private val dir: File,
    private val alias: String,
    private val log: AppLog,
) : SecretStore {
    override fun get(key: String): String? {
        val file = File(dir, key)
        val sealed =
            try {
                file.readBytes()
            } catch (e: FileNotFoundException) {
                if (file.exists()) throw unread("reading the API key's file", key, e) else return null
            } catch (e: IOException) {
                throw unread("reading the API key's file", key, e)
            }
        return try {
            val sealing = existingKey() ?: throw unread("opening the stored API key", key, NO_KEY)
            val buffer = ByteBuffer.wrap(sealed)
            val iv = ByteArray(buffer.get().toInt() and 0xFF).also(buffer::get)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, sealing, GCMParameterSpec(TAG_BITS, iv))
            String(cipher.doFinal(sealed, buffer.position(), buffer.remaining()))
        } catch (e: GeneralSecurityException) {
            throw unread("opening the stored API key", key, e)
        } catch (e: IOException) {
            throw unread("opening the Keystore", key, e)
        } catch (e: BufferUnderflowException) {
            // A truncated file: its IV runs past its end.
            throw unread("opening the stored API key", key, e)
        } catch (e: RuntimeException) {
            throw unread("opening the stored API key", key, e)
        }
    }

    override fun save(
        key: String,
        value: String?,
    ) {
        val file = File(dir, key)
        if (value == null) {
            try {
                Files.deleteIfExists(file.toPath())
            } catch (e: IOException) {
                throw failure("deleting the API key's file", e)
            }
            return
        }
        val sealed =
            try {
                val cipher = Cipher.getInstance(TRANSFORMATION)
                cipher.init(Cipher.ENCRYPT_MODE, existingKey() ?: newKey())
                val iv = cipher.iv
                val body = cipher.doFinal(value.toByteArray())
                ByteBuffer
                    .allocate(1 + iv.size + body.size)
                    .put(iv.size.toByte())
                    .put(iv)
                    .put(body)
                    .array()
            } catch (e: GeneralSecurityException) {
                throw failure("sealing the API key", e)
            } catch (e: IOException) {
                throw failure("opening the Keystore", e)
            } catch (e: RuntimeException) {
                throw failure("sealing the API key", e)
            }
        try {
            writeAtomically(file, sealed)
        } catch (e: IOException) {
            throw failure("writing the API key's file", e)
        }
    }

    private fun existingKey(): SecretKey? = keyStore().getKey(alias, null) as? SecretKey

    private fun newKey(): SecretKey {
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER)
        generator.init(
            KeyGenParameterSpec
                .Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(KEY_BITS)
                .build(),
        )
        return generator.generateKey()
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    /** The step and why it failed: an exception's class, never its message. */
    private fun failure(
        doing: String,
        why: String?,
    ) = StoreFailure.Failed(listOfNotNull(doing, why).joinToString(": "))

    private fun failure(
        doing: String,
        e: Exception,
    ) = failure(doing, e::class.simpleName)

    /** A failed [get]'s [failure], logged, since the binding drops a read's detail. */
    private fun unread(
        doing: String,
        key: String,
        why: String?,
    ): StoreFailure {
        log.warn("$doing failed ($key): $why")
        return failure(doing, why)
    }

    private fun unread(
        doing: String,
        key: String,
        e: Exception,
    ) = unread(doing, key, e::class.simpleName)

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val KEY_BITS = 256
        const val TAG_BITS = 128
        const val NO_KEY = "the Keystore holds no key for it"
    }
}

/**
 * Replace [file]'s contents with [bytes], whole or not at all: they are written to a file beside
 * it, synced, then moved over it in one step, so a save cut off by a crash or a full disk leaves
 * the old contents.
 */
private fun writeAtomically(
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
