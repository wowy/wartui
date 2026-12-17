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
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.WartuiIntent

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class PhoneWifiSyncTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var prefs: PhonePrefs

    private val saved = MutableStateFlow<PhonePrefsState?>(null)

    private fun phoneWifi(on: Boolean) = WartuiIntent.Settings(SettingsIntent.SetPhoneWifi(on))

    @Test
    fun `phone wifi sync sends switch when preferences have loaded`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            PhoneWifiSync(prefs, core, backgroundScope)
            runCurrent()

            // Unread, the default would be a guess.
            verifyNoInteractions(core)

            saved.value = PhonePrefsState(phoneWifi = true)
            runCurrent()

            verify(core).send(phoneWifi(true))
            verifyNoMoreInteractions(core)
        }

    @Test
    fun `phone wifi sync sends switch once when it changes`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            saved.value = PhonePrefsState()
            PhoneWifiSync(prefs, core, backgroundScope)
            runCurrent()

            // Another preference changing sends nothing.
            saved.value = PhonePrefsState(keepScreenOn = false)
            runCurrent()
            saved.value = PhonePrefsState(keepScreenOn = false, phoneWifi = true)
            runCurrent()
            saved.value = PhonePrefsState(phoneWifi = true)
            runCurrent()

            inOrder(core) {
                verify(core).send(phoneWifi(false))
                verify(core).send(phoneWifi(true))
            }
            verifyNoMoreInteractions(core)
        }
}
