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
import org.mockito.kotlin.any
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefsState

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class MapPrefsWatchTest {
    @Mock private lateinit var prefs: PhonePrefs

    @Mock private lateinit var cache: TileCache

    private val saved = MutableStateFlow<PhonePrefsState?>(null)

    private fun TestScope.watch() {
        whenever(prefs.state).thenReturn(saved)
        MapPrefsWatch(prefs, cache, backgroundScope)
        runCurrent()
    }

    @Test
    fun `map prefs watch clears tiles when streets turn off`() =
        runTest {
            saved.value = PhonePrefsState(streetsOnMap = true)
            watch()

            saved.value = PhonePrefsState(streetsOnMap = false)
            runCurrent()

            verifyBlocking(cache, times(1)) { clear() }
        }

    @Test
    fun `map prefs watch clears tiles at start when streets are off`() =
        runTest {
            saved.value = PhonePrefsState(streetsOnMap = false)

            watch()

            // The operator's config is set first, so the clear sets MapLibre up with it.
            val order = inOrder(cache)
            order.verifyBlocking(cache) { configure(MapCache.Mb100.bytes, false) }
            order.verifyBlocking(cache) { clear() }
        }

    @Test
    fun `map prefs watch leaves tiles when streets are on`() =
        runTest {
            watch()

            // Not loaded, then loaded with streets on.
            saved.value = PhonePrefsState(streetsOnMap = true)
            runCurrent()

            verifyBlocking(cache, never()) { clear() }
        }

    @Test
    fun `map prefs watch does nothing when prefs are unread`() =
        runTest {
            watch()

            verifyNoInteractions(cache)
        }

    @Test
    fun `map prefs watch sets the cache size when the choice changes`() =
        runTest {
            saved.value = PhonePrefsState()
            watch()

            saved.value = PhonePrefsState(mapCache = MapCache.Mb50)
            runCurrent()
            // A change to another preference sets nothing again.
            saved.value = PhonePrefsState(mapCache = MapCache.Mb50, keepScreenOn = false)
            runCurrent()

            verifyBlocking(cache, times(1)) { configure(MapCache.Mb100.bytes, false) }
            verifyBlocking(cache, times(1)) { configure(MapCache.Mb50.bytes, false) }
            verifyBlocking(cache, times(2)) { configure(any(), any()) }
        }

    @Test
    fun `map prefs watch turns map errors on when the switch is on`() =
        runTest {
            saved.value = PhonePrefsState()
            watch()

            saved.value = PhonePrefsState(mapErrorsLogged = true)
            runCurrent()

            verifyBlocking(cache, times(1)) { configure(MapCache.Mb100.bytes, true) }
        }
}
