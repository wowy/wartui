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
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.Units
import racing.deadbear.wartui.core.WartuiIntent

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class UnitsSyncTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var prefs: PhonePrefs

    private val saved = MutableStateFlow<PhonePrefsState?>(null)

    private val feet = Units(Distance.FEET, Temperature.CELSIUS)

    private fun units(units: Units) = WartuiIntent.Settings(SettingsIntent.SetUnits(units))

    @Test
    fun `units sync sends units when preferences have loaded`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            UnitsSync(prefs, core, backgroundScope)
            runCurrent()

            // Unread, the defaults would be a guess.
            verifyNoInteractions(core)

            saved.value = PhonePrefsState(units = feet)
            runCurrent()

            verify(core).send(units(feet))
            verifyNoMoreInteractions(core)
        }

    @Test
    fun `units sync sends units when units change`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            saved.value = PhonePrefsState()
            UnitsSync(prefs, core, backgroundScope)
            runCurrent()

            // Another preference changing sends nothing.
            saved.value = PhonePrefsState(keepScreenOn = false)
            runCurrent()
            saved.value = PhonePrefsState(keepScreenOn = false, units = feet)
            runCurrent()

            inOrder(core) {
                verify(core).send(units(Units(Distance.METERS, Temperature.CELSIUS)))
                verify(core).send(units(feet))
            }
            verifyNoMoreInteractions(core)
        }
}
