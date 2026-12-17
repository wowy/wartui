package racing.deadbear.wartui.appcore

import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.runTest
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
import racing.deadbear.wartui.core.MapBounds
import racing.deadbear.wartui.core.TerritoryCells
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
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
    fun `territory cells come from the handle when asked`() =
        runTest {
            whenever(handle.model()).thenReturn(numbered(1UL))
            val bounds = MapBounds(south = -0.5, west = -0.5, north = 0.5, east = 0.5)
            val cells = TerritoryCells.TooMany(revision = 3UL, line = TextLine("too many WDGWars territories in view: zoom in", Tone.HINT))
            whenever(handle.territoryCells(bounds, 12.0)).thenReturn(cells)
            val repository = ModelRepository(handle, backgroundScope, StandardTestDispatcher(testScheduler))

            val read = BindingAppCore(handle, repository, log).territoryCells(bounds, 12.0)

            assertEquals(cells, read)
        }
}
