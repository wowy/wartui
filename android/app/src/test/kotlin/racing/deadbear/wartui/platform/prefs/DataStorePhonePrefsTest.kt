package racing.deadbear.wartui.platform.prefs

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.io.TempDir
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.Units
import java.io.File

@OptIn(ExperimentalCoroutinesApi::class)
class DataStorePhonePrefsTest {
    @TempDir
    lateinit var dir: File

    private val file get() = File(dir, "phone_prefs.preferences_pb")

    /** Preferences over [file] in a scope of their own, which closes the store when cancelled. */
    private fun TestScope.open(): Pair<DataStorePhonePrefs, Job> {
        val job = Job()
        val scope = CoroutineScope(StandardTestDispatcher(testScheduler) + job)
        return DataStorePhonePrefs(PreferenceDataStoreFactory.create(scope = scope) { file }, scope) to job
    }

    @Test
    fun `phone prefs keep values when reopened`() =
        runTest {
            val changed =
                PhonePrefsState(
                    keepScreenOn = false,
                    vibrateOnLinkDrop = false,
                    streetsOnMap = false,
                    units = Units(Distance.FEET, Temperature.FAHRENHEIT),
                )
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
    fun `phone prefs read defaults when nothing was saved`() =
        runTest {
            val (prefs, job) = open()

            assertEquals(PhonePrefsState(), prefs.state.filterNotNull().first())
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
}
