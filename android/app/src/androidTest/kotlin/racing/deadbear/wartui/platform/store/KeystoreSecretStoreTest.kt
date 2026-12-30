package racing.deadbear.wartui.platform.store

import androidx.test.platform.app.InstrumentationRegistry
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import racing.deadbear.wartui.appcore.LogcatLog
import racing.deadbear.wartui.core.StoreFailure
import java.io.File
import java.security.KeyStore

/**
 * The Keystore's store on ART, which a JVM test cannot reach. It keeps a sealing key and a
 * directory of its own, apart from the app's, and deletes both after each test.
 */
class KeystoreSecretStoreTest {
    private val dir = File(InstrumentationRegistry.getInstrumentation().targetContext.cacheDir, "secrets-test")

    private val store = KeystoreSecretStore(dir, ALIAS, LogcatLog())

    @BeforeEach
    fun setUp() {
        dir.mkdirs()
    }

    @AfterEach
    fun tearDown() {
        dir.deleteRecursively()
        KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(ALIAS)
    }

    @Test
    fun `keystore secret store gives back each key when saved`() {
        // Placeholders, not real keys.
        store.save(WDGWARS, "wdg-placeholder")
        store.save(WIGLE_NAME, "AIDplaceholder")

        assertEquals("wdg-placeholder", store.get(WDGWARS))
        assertEquals("AIDplaceholder", store.get(WIGLE_NAME))
    }

    @Test
    fun `keystore secret store returns null when nothing was saved`() {
        assertNull(store.get(WDGWARS))
    }

    @Test
    fun `keystore secret store deletes key when value is null`() {
        store.save(WDGWARS, "wdg-placeholder")

        store.save(WDGWARS, null)

        assertNull(store.get(WDGWARS))
        assertFalse(File(dir, WDGWARS).exists())
    }

    @Test
    fun `keystore secret store reads other keys when one is unreadable`() {
        store.save(WDGWARS, "wdg-placeholder")
        store.save(WIGLE_NAME, "AIDplaceholder")
        store.save(WIGLE_TOKEN, "token-placeholder")
        File(dir, WIGLE_NAME).writeBytes(ByteArray(40))

        assertThrows<StoreFailure.Failed> { store.get(WIGLE_NAME) }

        assertEquals("wdg-placeholder", store.get(WDGWARS))
        assertEquals("token-placeholder", store.get(WIGLE_TOKEN))
    }

    private companion object {
        const val ALIAS = "wartui-api-keys-test"
        const val WDGWARS = "api-keys.wdgwars"
        const val WIGLE_NAME = "api-keys.wigle-name"
        const val WIGLE_TOKEN = "api-keys.wigle-token"
    }
}
