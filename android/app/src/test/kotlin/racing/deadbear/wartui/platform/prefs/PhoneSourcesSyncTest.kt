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
class PhoneSourcesSyncTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var prefs: PhonePrefs

    private val saved = MutableStateFlow<PhonePrefsState?>(null)

    private fun phoneWifi(on: Boolean) = WartuiIntent.Settings(SettingsIntent.SetPhoneWifi(on))

    private fun phoneBluetooth(on: Boolean) = WartuiIntent.Settings(SettingsIntent.SetPhoneBluetooth(on))

    private fun phoneCell(on: Boolean) = WartuiIntent.Settings(SettingsIntent.SetPhoneCell(on))

    @Test
    fun `phone sources sync sends every switch when preferences have loaded`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            PhoneSourcesSync(prefs, core, backgroundScope)
            runCurrent()

            // Unread, the defaults would be a guess.
            verifyNoInteractions(core)

            saved.value = PhonePrefsState(phoneBluetooth = true)
            runCurrent()

            verify(core).send(phoneWifi(false))
            verify(core).send(phoneBluetooth(true))
            verify(core).send(phoneCell(true))
            verifyNoMoreInteractions(core)
        }

    @Test
    fun `phone sources sync sends one switch once when it alone changes`() =
        runTest {
            whenever(prefs.state).thenReturn(saved)
            saved.value = PhonePrefsState()
            PhoneSourcesSync(prefs, core, backgroundScope)
            runCurrent()

            // Another preference changing sends nothing.
            saved.value = PhonePrefsState(keepScreenOn = false)
            runCurrent()
            saved.value = PhonePrefsState(keepScreenOn = false, phoneWifi = true)
            runCurrent()
            saved.value = PhonePrefsState(phoneWifi = true)
            runCurrent()
            saved.value = PhonePrefsState(phoneWifi = true, phoneBluetooth = true)
            runCurrent()
            saved.value = PhonePrefsState(phoneWifi = true, phoneBluetooth = true, phoneCell = false)
            runCurrent()

            inOrder(core) {
                verify(core).send(phoneWifi(false))
                verify(core).send(phoneBluetooth(false))
                verify(core).send(phoneCell(true))
                verify(core).send(phoneWifi(true))
                verify(core).send(phoneBluetooth(true))
                verify(core).send(phoneCell(false))
            }
            verifyNoMoreInteractions(core)
        }
}
