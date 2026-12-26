package racing.deadbear.wartui.platform.prefs

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.api.io.TempDir
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.Units
import java.io.File
import java.io.IOException

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class DataStorePhonePrefsTest {
    @TempDir
    lateinit var dir: File

    @Mock private lateinit var log: AppLog

    private val file get() = File(dir, "phone_prefs.preferences_pb")

    private val changed =
        PhonePrefsState(
            keepScreenOn = false,
            vibrateOnLinkDrop = false,
            streetsOnMap = false,
            units = Units(Distance.FEET, Temperature.FAHRENHEIT),
            mapCache = MapCache.Mb200,
            mapErrorsLogged = true,
            territoriesShown = true,
            territoryRefresh = RefreshAge.TWELVE_HOURS,
            keepRadius = KeepRadius.LARGE,
            streetsKeepRadius = KeepRadius.MEDIUM,
            phoneWifi = true,
            phoneBluetooth = true,
            phoneCell = false,
        )

    /** A scope of the test's own, which closes a store on it when cancelled. */
    private fun TestScope.storeScope(): Pair<CoroutineScope, Job> {
        val job = Job()
        return CoroutineScope(StandardTestDispatcher(testScheduler) + job) to job
    }

    /** Preferences over [file], built as the application builds them. */
    private fun TestScope.open(): Pair<DataStorePhonePrefs, Job> {
        val (scope, job) = storeScope()
        return DataStorePhonePrefs(phonePrefsStore(scope) { file }, scope, log) to job
    }

    @Test
    fun `phone prefs keep values when reopened`() =
        runTest {
            val (first, firstJob) = open()
            first.update { changed }
            assertEquals(changed, first.state.filterNotNull().first { it == changed })
            // DataStore allows one instance per file: the first closes before the second opens.
            firstJob.cancelAndJoin()

            val (second, secondJob) = open()

            assertEquals(changed, second.state.filterNotNull().first())
            secondJob.cancelAndJoin()
        }

    @Test
    fun `phone prefs read the default cache size when its saved name is unknown`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            // A name no build has a case for, beside a known value that still reads.
            store.edit { saved ->
                saved[stringPreferencesKey("map_cache")] = "Mb75"
                saved[booleanPreferencesKey("map_errors_logged")] = true
            }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertEquals(MapCache.Mb100, read.mapCache)
            assertTrue(read.mapErrorsLogged)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read the territory defaults when the file was saved before them`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            // A file holding another preference and neither territory key.
            store.edit { saved -> saved[booleanPreferencesKey("streets_on_map")] = false }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertFalse(read.territoriesShown)
            assertEquals(RefreshAge.THREE_HOURS, read.territoryRefresh)
            assertFalse(read.streetsOnMap)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read the default refresh after when its saved name is unknown`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            store.edit { saved ->
                saved[stringPreferencesKey("territory_refresh")] = "FOUR_HOURS"
                saved[booleanPreferencesKey("territories_shown")] = true
            }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertEquals(RefreshAge.THREE_HOURS, read.territoryRefresh)
            assertTrue(read.territoriesShown)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read 3 h refresh after when never was saved`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            store.edit { saved ->
                // Never is not a choice, so a phone that saved it reads the default.
                saved[stringPreferencesKey("territory_refresh")] = "NEVER"
                saved[booleanPreferencesKey("territories_shown")] = true
            }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertEquals(RefreshAge.THREE_HOURS, read.territoryRefresh)
            assertTrue(read.territoriesShown)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read the small keep radius when none was saved`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            // A file holding another preference and no keep radius.
            store.edit { saved -> saved[booleanPreferencesKey("territories_shown")] = true }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertEquals(KeepRadius.SMALL, read.keepRadius)
            assertTrue(read.territoriesShown)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read the small keep radius when its saved name is unknown`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            store.edit { saved ->
                saved[stringPreferencesKey("keep_radius")] = "HUGE"
                saved[booleanPreferencesKey("territories_shown")] = true
            }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertEquals(KeepRadius.SMALL, read.keepRadius)
            assertTrue(read.territoriesShown)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read the small streets keep radius when none was saved`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            // A file holding the territories' keep radius and no streets keep radius.
            store.edit { saved -> saved[stringPreferencesKey("keep_radius")] = "LARGE" }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertEquals(KeepRadius.SMALL, read.streetsKeepRadius)
            assertEquals(KeepRadius.LARGE, read.keepRadius)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read the small streets keep radius when its saved name is unknown`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            store.edit { saved ->
                saved[stringPreferencesKey("streets_keep_radius")] = "HUGE"
                saved[booleanPreferencesKey("territories_shown")] = true
            }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertEquals(KeepRadius.SMALL, read.streetsKeepRadius)
            assertTrue(read.territoriesShown)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs keep the streets keep radius apart from the territories one when reopened`() =
        runTest {
            val (first, firstJob) = open()
            val radii = PhonePrefsState(keepRadius = KeepRadius.SMALL, streetsKeepRadius = KeepRadius.LARGE)
            first.update { radii }
            assertEquals(radii, first.state.filterNotNull().first { it == radii })
            firstJob.cancelAndJoin()

            val (second, secondJob) = open()

            assertEquals(radii, second.state.filterNotNull().first())
            secondJob.cancelAndJoin()
        }

    @Test
    fun `phone prefs read defaults when nothing was saved`() =
        runTest {
            val (prefs, job) = open()

            assertEquals(PhonePrefsState(), prefs.state.filterNotNull().first())
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read phone bluetooth off when the file was saved before it`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            store.edit { saved -> saved[booleanPreferencesKey("phone_wifi")] = true }
            val prefs = DataStorePhonePrefs(store, scope, log)

            val read = prefs.state.filterNotNull().first()
            assertTrue(read.phoneWifi)
            assertFalse(read.phoneBluetooth)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read phone cell on when the file was saved before it`() =
        runTest {
            val (scope, job) = storeScope()
            val store = phonePrefsStore(scope) { file }
            store.edit { saved -> saved[booleanPreferencesKey("phone_wifi")] = true }
            val prefs = DataStorePhonePrefs(store, scope, log)

            assertTrue(
                prefs.state
                    .filterNotNull()
                    .first()
                    .phoneCell,
            )
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs state is null when nothing has loaded yet`() =
        runTest {
            val (prefs, job) = open()

            // Nothing has run on the store's scope, so nothing has been read.
            assertNull(prefs.state.value)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs read defaults when file is corrupt`() =
        runTest {
            file.writeBytes(CORRUPT)
            val (prefs, job) = open()

            assertEquals(PhonePrefsState(), prefs.state.filterNotNull().first())
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs keep a change when file was corrupt`() =
        runTest {
            file.writeBytes(CORRUPT)
            val (prefs, job) = open()

            // The corrupt file is replaced, so the save lands rather than failing on its bytes.
            prefs.update { changed }

            assertEquals(changed, prefs.state.filterNotNull().first { it == changed })
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs do not throw when save fails`() =
        runTest {
            val (scope, job) = storeScope()
            val prefs = DataStorePhonePrefs(FailingSaves(), scope, log)
            runCurrent()

            prefs.update { changed }
            runCurrent()

            assertEquals(PhonePrefsState(), prefs.state.value)
            job.cancelAndJoin()
        }

    @Test
    fun `phone prefs pick up saved values after a read error`() =
        runTest {
            val (scope, job) = storeScope()
            val prefs = DataStorePhonePrefs(FailsFirstRead(phonePrefsStore(scope) { file }), scope, log)

            assertEquals(PhonePrefsState(), prefs.state.filterNotNull().first())
            prefs.update { changed }

            // The read is tried again after a wait, on virtual time, and finds the save.
            assertEquals(changed, prefs.state.filterNotNull().first { it == changed })
            job.cancelAndJoin()
        }

    private companion object {
        /** Bytes no preferences file holds: each starts a varint that never ends. */
        val CORRUPT = ByteArray(16) { 0xFF.toByte() }
    }
}

/** A store whose saves fail, as on a full disk. */
private class FailingSaves : DataStore<Preferences> {
    override val data: Flow<Preferences> = flowOf(emptyPreferences())

    override suspend fun updateData(transform: suspend (Preferences) -> Preferences): Preferences = throw IOException("disk full")
}

/** [store], whose first read fails. */
private class FailsFirstRead(
    private val store: DataStore<Preferences>,
) : DataStore<Preferences> {
    private var reads = 0

    override val data: Flow<Preferences> =
        flow {
            reads += 1
            if (reads == 1) throw IOException("read failed")
            emitAll(store.data)
        }

    override suspend fun updateData(transform: suspend (Preferences) -> Preferences): Preferences = store.updateData(transform)
}
