package racing.deadbear.wartui.platform.store

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.api.io.TempDir
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.MethodSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.verify
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.SettingChange
import racing.deadbear.wartui.core.StoreFailure
import racing.deadbear.wartui.core.StoredValue
import java.io.File

/**
 * The settings store over a real DataStore on a file. The store's calls block, as the binding's do,
 * so DataStore runs on the I/O dispatcher here too: virtual time stands still under a blocked test.
 */
@ExtendWith(MockitoExtension::class)
class DataStoreSettingsStoreTest {
    @TempDir
    lateinit var dir: File

    @Mock private lateinit var log: AppLog

    private val file get() = File(dir, "settings.preferences_pb")

    /** Run [work] on a store over [file], then close it: DataStore allows one instance per file. */
    private suspend fun <T> opened(
        file: File = this.file,
        work: suspend (DataStoreSettingsStore, DataStore<Preferences>) -> T,
    ): T {
        val job = Job()
        try {
            val data = settingsDataStore(CoroutineScope(Dispatchers.IO + job)) { file }
            return work(DataStoreSettingsStore(data, log), data)
        } finally {
            job.cancelAndJoin()
        }
    }

    private suspend fun save(vararg changes: SettingChange) = opened { store, _ -> store.save(changes.toList()) }

    private suspend fun read(key: String): StoredValue? = opened { store, _ -> store.get(key) }

    @ParameterizedTest
    @MethodSource("values")
    fun `settings store gives back each kind of value when reopened`(value: StoredValue) =
        runTest {
            save(SettingChange("example.key", value))

            assertEquals(value, read("example.key"))
        }

    @Test
    fun `settings store keeps list order when reopened`() =
        runTest {
            // Neither sorted nor in the order a hash gives.
            val ssids = List(40) { "Example ${(it * 17) % 40}" }

            save(SettingChange(EXCLUDED, StoredValue.Texts(ssids)))

            assertEquals(StoredValue.Texts(ssids), read(EXCLUDED))
        }

    @Test
    fun `settings store returns null when nothing is stored`() =
        runTest {
            assertNull(read(EXCLUDED))
        }

    @Test
    fun `settings store makes every change when a batch is saved`() =
        runTest {
            save(
                SettingChange("device.link", StoredValue.Text("usb")),
                SettingChange("gps.rate-hz", StoredValue.Number(5)),
            )

            save(
                SettingChange("device.link", null),
                SettingChange("gps.rate-hz", StoredValue.Number(10)),
                SettingChange("device.remember", StoredValue.Flag(false)),
            )

            opened { store, _ ->
                assertNull(store.get("device.link"))
                assertEquals(StoredValue.Number(10), store.get("gps.rate-hz"))
                assertEquals(StoredValue.Flag(false), store.get("device.remember"))
            }
        }

    @Test
    fun `settings store gives value as it is when its kind is wrong`() =
        runTest {
            save(SettingChange("gps.rate-hz", StoredValue.Text("ten")))

            assertEquals(StoredValue.Text("ten"), read("gps.rate-hz"))
        }

    @ParameterizedTest
    @MethodSource("values")
    fun `settings store removes entry whatever its kind`(value: StoredValue) =
        runTest {
            save(SettingChange("example.key", value))

            // The library removes a value of the wrong kind, which only its name finds.
            save(SettingChange("example.key", null))

            assertNull(read("example.key"))
        }

    @Test
    fun `settings store throws when type is no kind of setting`() =
        runTest {
            opened { store, data ->
                data.edit { it[floatPreferencesKey("gps.rate-hz")] = 9.5f }

                val failure = assertThrows<StoreFailure.Failed> { store.get("gps.rate-hz") }

                assertEquals("reading gps.rate-hz: a Float is no kind of setting", failure.detail)
            }
        }

    @Test
    fun `settings store never reads excluded list as absent when file is corrupt`() =
        runTest {
            file.writeBytes(CORRUPT)

            // Text where the list belongs is what the app core reads as a list it cannot read. The
            // file is replaced at the first read, and must still say so at each later launch.
            repeat(3) { assertEquals(StoredValue.Text("unreadable"), read(EXCLUDED)) }
        }

    @Test
    fun `settings store saves new list when file was corrupt`() =
        runTest {
            file.writeBytes(CORRUPT)

            save(SettingChange(EXCLUDED, StoredValue.Texts(emptyList())))

            assertEquals(StoredValue.Texts(emptyList()), read(EXCLUDED))
        }

    @Test
    fun `settings store names step and exception class when a read fails`() =
        runTest {
            // A directory where the file belongs: it exists, and reading it fails.
            file.mkdir()

            val failure = assertThrows<StoreFailure.Failed> { read(EXCLUDED) }

            assertEquals("reading excluded-ssids: IOException", failure.detail)
            verify(log).warn("reading excluded-ssids failed: IOException")
        }

    @Test
    fun `settings store names step and exception class when a save fails`() =
        runTest {
            // A file where the directory belongs, so nothing can be written under it.
            val blocked = File(dir, "blocked").apply { writeText("") }

            val failure =
                assertThrows<StoreFailure.Failed> {
                    opened(File(blocked, "settings.preferences_pb")) { store, _ ->
                        store.save(listOf(SettingChange(EXCLUDED, StoredValue.Texts(listOf("Example Home")))))
                    }
                }

            // The whole detail: no value, and none of the exception's words, which hold a path.
            assertEquals("writing the settings: IOException", failure.detail)
        }

    companion object {
        private const val EXCLUDED = "excluded-ssids"

        /** Bytes no preferences file holds: each starts a varint that never ends. */
        private val CORRUPT = ByteArray(16) { 0xFF.toByte() }

        @JvmStatic
        fun values() =
            listOf(
                StoredValue.Flag(true),
                StoredValue.Number(10),
                StoredValue.Text("bluetooth"),
                StoredValue.Texts(listOf("Example Office", "Example Home")),
                StoredValue.Texts(emptyList()),
            )
    }
}
