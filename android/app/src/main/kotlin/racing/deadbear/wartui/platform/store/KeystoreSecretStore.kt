package racing.deadbear.wartui.platform.store

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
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
 * The key never leaves the Keystore, and the plaintext is never logged or written anywhere else;
 * a failure's detail names the operation, never the text. A file whose key is gone, as after the
 * Keystore was cleared, fails to load rather than reading as no keys, so the settings refuse to
 * open and the operator's reset clears both.
 *
 * The Keystore also fails with unchecked exceptions, `ProviderException` and
 * `IllegalStateException` among them. Each is a [StoreFailure] too: [load] runs as the settings
 * open at launch, and one escaping would crash the app on every launch rather than reach the
 * reset. Its detail names the operation and the exception's class alone, as its message is
 * unvetted.
 *
 * The file is the IV's length, the IV, then the ciphertext with its tag.
 */
class KeystoreSecretStore(
    private val file: File,
    private val alias: String,
) : SecretStore,
    ClearableSecrets {
    override fun load(): String? {
        val sealed =
            try {
                file.readBytes()
            } catch (e: FileNotFoundException) {
                if (file.exists()) throw failure("reading the keys' file", e) else return null
            } catch (e: IOException) {
                throw failure("reading the keys' file", e)
            }
        return try {
            val key = existingKey() ?: throw StoreFailure.Failed("the Keystore holds no key for the stored API keys")
            val buffer = ByteBuffer.wrap(sealed)
            val iv = ByteArray(buffer.get().toInt() and 0xFF).also(buffer::get)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
            String(cipher.doFinal(sealed, buffer.position(), buffer.remaining()))
        } catch (e: GeneralSecurityException) {
            throw failure("opening the stored API keys", e)
        } catch (e: IOException) {
            throw failure("opening the Keystore", e)
        } catch (e: BufferUnderflowException) {
            // A truncated file: its IV runs past its end.
            throw failure("opening the stored API keys", e)
        } catch (e: RuntimeException) {
            throw unchecked("opening the stored API keys", e)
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
                throw unchecked("sealing the API keys", e)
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
            throw unchecked("deleting the API keys' key", e)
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

    private fun failure(
        doing: String,
        e: Exception,
    ) = StoreFailure.Failed(listOfNotNull(doing, e::class.simpleName, e.message).joinToString(": "))

    private fun unchecked(
        doing: String,
        e: RuntimeException,
    ) = StoreFailure.Failed(listOfNotNull(doing, e::class.simpleName).joinToString(": "))

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val KEY_BITS = 256
        const val TAG_BITS = 128
    }
}

/** What a reset clears of the API keys' store. */
fun interface ClearableSecrets {
    fun clear()
}
