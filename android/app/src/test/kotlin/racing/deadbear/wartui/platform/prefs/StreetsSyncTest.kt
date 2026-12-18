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
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.WartuiIntent

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class StreetsSyncTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var prefs: PhonePrefs

    private val saved = MutableStateFlow<PhonePrefsState?>(null)

    private fun streets(on: Boolean) = WartuiIntent.Map(MapIntent.Streets(on))

    @Test
    fun `streets sync sends nothing when preferences have not loaded`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            StreetsSync(prefs, core, backgroundScope)
            runCurrent()

            verifyNoInteractions(core)
        }

    @Test
    fun `streets sync sends the switch when preferences load and each time it changes`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            StreetsSync(prefs, core, backgroundScope)

            saved.value = PhonePrefsState()
            runCurrent()
            saved.value = PhonePrefsState(streetsOnMap = false)
            runCurrent()

            inOrder(core) {
                verify(core).send(streets(true))
                verify(core).send(streets(false))
            }
            verifyNoMoreInteractions(core)
        }

    @Test
    fun `streets sync sends nothing when another preference changes`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            saved.value = PhonePrefsState()
            StreetsSync(prefs, core, backgroundScope)
            runCurrent()

            saved.value = PhonePrefsState(streetsKeepRadius = KeepRadius.LARGE, territoriesShown = true)
            runCurrent()

            verify(core).send(streets(true))
            verifyNoMoreInteractions(core)
        }
}
