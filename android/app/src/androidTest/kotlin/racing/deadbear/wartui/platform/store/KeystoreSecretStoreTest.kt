package racing.deadbear.wartui.platform.store

import androidx.test.platform.app.InstrumentationRegistry
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.appcore.LogcatLog
import java.io.File

/**
 * The Keystore's store on ART, which a JVM test cannot reach. It keeps a key and a file of its
 * own, apart from the app's, and deletes both after each test.
 */
class KeystoreSecretStoreTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private val store = KeystoreSecretStore(File(context.cacheDir, "api-keys-test"), "wartui-api-keys-test", LogcatLog())

    @AfterEach
    fun tearDown() {
        store.clear()
    }

    @Test
    fun `keystore secret store gives back keys when saved`() {
        // Placeholders, not real keys.
        val keys = "[api-keys]\nwdgwars = \"wdg-placeholder\"\nwigle-name = \"AIDplaceholder\"\n"

        store.save(keys)

        assertEquals(keys, store.load())
    }

    @Test
    fun `keystore secret store returns null when nothing was saved`() {
        assertNull(store.load())
    }
}
