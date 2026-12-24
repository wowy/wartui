package racing.deadbear.wartui.appcore

import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.verify
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.core.DeviceIntent
import racing.deadbear.wartui.core.WartuiIntent

@ExtendWith(MockitoExtension::class)
class BindingAppCoreTest {
    @Mock private lateinit var handle: CoreHandle

    @Mock private lateinit var log: AppLog

    @Test
    fun `binding app core logs only the type when an intent is rejected`() =
        runTest {
            whenever(handle.model()).thenReturn(numbered(1UL))
            val intent = WartuiIntent.Device(DeviceIntent.Connect(bridge = "field-text"))
            whenever(handle.send(intent)).thenReturn(Sent.ShutDown)
            val repository = ModelRepository(handle, backgroundScope, StandardTestDispatcher(testScheduler))

            BindingAppCore(handle, repository, log).send(intent)

            val message = argumentCaptor<String>()
            verify(log).warn(message.capture())
            assertEquals("rejected Device", message.firstValue)
            assertFalse(message.firstValue.contains("field-text"), "the log carries the intent's text")
        }

    @Test
    fun `binding app core gives the handle's territory tile when asked`() =
        runTest {
            whenever(handle.model()).thenReturn(numbered(1UL))
            val tile = byteArrayOf(1, 2, 3)
            whenever(handle.territoryTile(7u, 64u, 63u)).thenReturn(tile)
            val repository = ModelRepository(handle, backgroundScope, StandardTestDispatcher(testScheduler))

            val read = BindingAppCore(handle, repository, log).territoryTile(7u, 64u, 63u)

            assertArrayEquals(tile, read)
        }
}
