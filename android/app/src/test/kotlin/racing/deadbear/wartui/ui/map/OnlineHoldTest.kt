package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.clearInvocations
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever

@ExtendWith(MockitoExtension::class)
class OnlineHoldTest {
    @Mock private lateinit var connection: MapConnection

    @Mock private lateinit var watch: AutoCloseable

    private lateinit var hold: OnlineHold

    /** Told of each network that returns. */
    @Mock private lateinit var returned: () -> Unit

    private val map = Any()

    @BeforeEach
    fun setUp() {
        hold = OnlineHold(connection)
    }

    /** Holds with [network] there at the start, and gives what the watch reports to. */
    private fun held(network: Long?): (Long?) -> Unit {
        whenever(connection.network()).thenReturn(network)
        whenever(connection.watch(any())).thenReturn(watch)
        hold.hold(map, returned)
        val changed = argumentCaptor<(Long?) -> Unit>()
        verify(connection).watch(changed.capture())
        verify(connection).tell(true)
        clearInvocations(connection)
        return changed.firstValue
    }

    private fun verifyRetry() {
        val order = inOrder(connection, returned)
        order.verify(connection).tell(false)
        order.verify(connection).tell(true)
        // After MapLibre is back online, so what the holder has it ask for goes out.
        order.verify(returned).invoke()
        order.verifyNoMoreInteractions()
    }

    @Test
    fun `online hold tells the map nothing when the watch reports the network that was there`() {
        val changed = held(network = 5L)

        changed(5L)

        verifyNoInteractions(connection, returned)
    }

    @Test
    fun `online hold makes the map ask again when a network comes`() {
        val changed = held(network = null)

        changed(5L)

        verifyRetry()
    }

    @Test
    fun `online hold keeps the map online when the network goes and asks again as one returns`() {
        val changed = held(network = 5L)
        changed(5L)

        changed(null)
        verifyNoInteractions(connection)
        changed(6L)

        verifyRetry()
    }

    @Test
    fun `online hold makes the map ask again when the network returned before the watch began`() {
        val changed = held(network = 5L)

        // The first report names another network than the one read as the hold began.
        changed(6L)

        verifyRetry()
    }

    @Test
    fun `online hold leaves the map to the phone when it is dropped`() {
        val changed = held(network = 5L)

        hold.drop(map)
        changed(6L)

        verify(watch).close()
        verify(connection).tell(null)
        verify(connection, never()).tell(true)
        verifyNoInteractions(returned)
    }

    @Test
    fun `online hold stays while another map holds it`() {
        held(network = 5L)
        val next = Any()

        hold.hold(next) {}
        hold.hold(map, returned)
        hold.drop(map)
        verifyNoInteractions(connection, watch)
        hold.drop(next)

        verify(connection).tell(null)
    }

    @Test
    fun `online hold tells every holder when a network comes`() {
        val changed = held(network = null)
        val told = mutableListOf<String>()
        hold.hold(Any()) { told += "next" }

        changed(5L)

        verify(returned).invoke()
        assertEquals(listOf("next"), told)
    }

    @Test
    fun `online hold tells the map nothing when one that never held it is dropped`() {
        hold.drop(map)

        verifyNoInteractions(connection)
    }
}
