package racing.deadbear.wartui.platform.prefs

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.verifyNoMoreInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.TerritoryPrefs
import racing.deadbear.wartui.core.WartuiIntent

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class TerritorySyncTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var prefs: PhonePrefs

    private val saved = MutableStateFlow<PhonePrefsState?>(null)

    private fun territories(
        shown: Boolean,
        refresh: RefreshAge,
    ) = WartuiIntent.Map(MapIntent.Territories(TerritoryPrefs(shown, refresh)))

    @Test
    fun `territory sync sends nothing when preferences have not loaded`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            TerritorySync(prefs, core, backgroundScope)
            runCurrent()

            // Unread, the defaults would be a guess.
            verifyNoInteractions(core)
        }

    @Test
    fun `territory sync sends preferences when they have loaded`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            TerritorySync(prefs, core, backgroundScope)
            runCurrent()

            saved.value = PhonePrefsState(territoriesShown = true, territoryRefresh = RefreshAge.ONE_DAY)
            runCurrent()

            verify(core).send(territories(true, RefreshAge.ONE_DAY))
            verifyNoMoreInteractions(core)
        }

    @Test
    fun `territory sync sends again when the switch or refresh after changes`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            saved.value = PhonePrefsState()
            TerritorySync(prefs, core, backgroundScope)
            runCurrent()

            saved.value = PhonePrefsState(territoriesShown = true)
            runCurrent()
            saved.value = PhonePrefsState(territoriesShown = true, territoryRefresh = RefreshAge.ONE_DAY)
            runCurrent()

            inOrder(core) {
                verify(core).send(territories(false, RefreshAge.THREE_HOURS))
                verify(core).send(territories(true, RefreshAge.THREE_HOURS))
                verify(core).send(territories(true, RefreshAge.ONE_DAY))
            }
            verifyNoMoreInteractions(core)
        }

    @Test
    fun `territory sync sends nothing when another preference changes`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            saved.value = PhonePrefsState()
            TerritorySync(prefs, core, backgroundScope)
            runCurrent()

            saved.value = PhonePrefsState(streetsOnMap = false, keepScreenOn = false)
            runCurrent()

            verify(core).send(territories(false, RefreshAge.THREE_HOURS))
            verifyNoMoreInteractions(core)
        }
}
