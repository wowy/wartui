package racing.deadbear.wartui.platform.store

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.SecretStore
import racing.deadbear.wartui.core.StoreFailure
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.nio.BufferUnderflowException
import java.nio.ByteBuffer
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The binding's [SecretStore]: the API keys' text sealed with an AES-GCM key the Android Keystore
 * holds, and kept as ciphertext in [file], in the app's private storage.
 *
 * The key never leaves the Keystore, and the plaintext is never logged or written anywhere else.
 * A file whose key is gone, as after the Keystore was cleared, fails to load rather than reading
 * as no keys, so the settings refuse to open and the operator's reset clears both.
 *
 * The Keystore also fails with unchecked exceptions, `ProviderException` and
 * `IllegalStateException` among them. Each is a [StoreFailure] too: [load] runs as the settings
 * open at launch, and one escaping would crash the app on every launch rather than reach the
 * reset.
 *
 * Every failure's detail is the step and the exception's class, never its message. The binding
 * logs a failed save's detail, an exception's message is unvetted, and this store holds the keys,
 * which no log may carry. The binding drops a failed [load]'s detail, so [load] logs its failure
 * to [log] here, as the step, the file and the class.
 *
 * The file is the IV's length, the IV, then the ciphertext with its tag.
 */
class KeystoreSecretStore(
    private val file: File,
    private val alias: String,
    private val log: AppLog,
) : SecretStore,
    ClearableSecrets {
    override fun load(): String? {
        val sealed =
            try {
                file.readBytes()
            } catch (e: FileNotFoundException) {
                if (file.exists()) throw unread("reading the keys' file", e) else return null
            } catch (e: IOException) {
                throw unread("reading the keys' file", e)
            }
        return try {
            val key = existingKey() ?: throw unread("opening the stored API keys", NO_KEY)
            val buffer = ByteBuffer.wrap(sealed)
            val iv = ByteArray(buffer.get().toInt() and 0xFF).also(buffer::get)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
            String(cipher.doFinal(sealed, buffer.position(), buffer.remaining()))
        } catch (e: GeneralSecurityException) {
            throw unread("opening the stored API keys", e)
        } catch (e: IOException) {
            throw unread("opening the Keystore", e)
        } catch (e: BufferUnderflowException) {
            // A truncated file: its IV runs past its end.
            throw unread("opening the stored API keys", e)
        } catch (e: RuntimeException) {
            throw unread("opening the stored API keys", e)
        }
    }

    override fun save(text: String) {
        val sealed =
            try {
                val cipher = Cipher.getInstance(TRANSFORMATION)
                cipher.init(Cipher.ENCRYPT_MODE, existingKey() ?: newKey())
                val iv = cipher.iv
                val body = cipher.doFinal(text.toByteArray())
                ByteBuffer
                    .allocate(1 + iv.size + body.size)
                    .put(iv.size.toByte())
                    .put(iv)
                    .put(body)
                    .array()
            } catch (e: GeneralSecurityException) {
                throw failure("sealing the API keys", e)
            } catch (e: IOException) {
                throw failure("opening the Keystore", e)
            } catch (e: RuntimeException) {
                throw failure("sealing the API keys", e)
            }
        try {
            writeAtomically(file, sealed)
        } catch (e: IOException) {
            throw failure("writing the keys' file", e)
        }
    }

    /** Delete the ciphertext and its key, for a reset. */
    override fun clear() {
        file.delete()
        try {
            keyStore().deleteEntry(alias)
        } catch (e: GeneralSecurityException) {
            throw failure("deleting the API keys' key", e)
        } catch (e: IOException) {
            throw failure("deleting the API keys' key", e)
        } catch (e: RuntimeException) {
            throw failure("deleting the API keys' key", e)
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

    /** A failed [load]'s [failure], logged, since the binding drops a read's detail. */
    private fun unread(
        doing: String,
        why: String?,
    ): StoreFailure {
        log.warn("$doing failed (${file.name}): $why")
        return failure(doing, why)
    }

    private fun unread(
        doing: String,
        e: Exception,
    ) = unread(doing, e::class.simpleName)

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val KEY_BITS = 256
        const val TAG_BITS = 128
        const val NO_KEY = "the Keystore holds no key for them"
    }
}

/** What a reset clears of the API keys' store. */
fun interface ClearableSecrets {
    fun clear()
}
