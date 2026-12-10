package racing.deadbear.wartui.platform.map

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.times
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefsState

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class StreetsCacheWatchTest {
    @Mock private lateinit var prefs: PhonePrefs

    @Mock private lateinit var cache: TileCache

    private val saved = MutableStateFlow<PhonePrefsState?>(null)

    private fun TestScope.watch() {
        whenever(prefs.state).thenReturn(saved)
        StreetsCacheWatch(prefs, cache, backgroundScope)
        runCurrent()
    }

    @Test
    fun `streets cache watch clears cache when streets turn off`() =
        runTest {
            saved.value = PhonePrefsState(streetsOnMap = true)
            watch()

            saved.value = PhonePrefsState(streetsOnMap = false)
            runCurrent()

            verifyBlocking(cache, times(1)) { clear() }
        }

    @Test
    fun `streets cache watch clears cache at start when streets are off`() =
        runTest {
            saved.value = PhonePrefsState(streetsOnMap = false)

            watch()

            verifyBlocking(cache, times(1)) { clear() }
        }

    @Test
    fun `streets cache watch leaves cache when streets are on`() =
        runTest {
            watch()

            // Not loaded, then loaded with streets on.
            saved.value = PhonePrefsState(streetsOnMap = true)
            runCurrent()

            verifyNoInteractions(cache)
        }
}
