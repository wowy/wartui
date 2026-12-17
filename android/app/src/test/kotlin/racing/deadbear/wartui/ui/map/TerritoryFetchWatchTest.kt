package racing.deadbear.wartui.ui.map

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.platform.net.RxBytes
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.TestTimeSource

@ExtendWith(MockitoExtension::class)
class TerritoryFetchWatchTest {
    @Mock private lateinit var rx: RxBytes

    private val lines = mutableListOf<String>()
    private val clock = TestTimeSource()

    @Test
    fun `fetch watch logs the span and bytes once when the state leaves fetching`() {
        whenever(rx.received()).thenReturn(1_000L, 251_000L)
        val watch = TerritoryFetchWatch(rx, BenchLog { lines += it() }, clock)

        watch.on(TerritoryState.READY)
        watch.on(TerritoryState.FETCHING)
        clock += 840.milliseconds
        watch.on(TerritoryState.FETCHING)
        watch.on(TerritoryState.READY)
        watch.on(TerritoryState.READY)

        assertEquals(listOf("fetching span_ms=840.0 rx_bytes=250000 state_after=READY"), lines)
    }

    @Test
    fun `fetch watch logs no bytes when the phone does not count them`() {
        whenever(rx.received()).thenReturn(null)
        val watch = TerritoryFetchWatch(rx, BenchLog { lines += it() }, clock)

        watch.on(TerritoryState.FETCHING)
        watch.on(TerritoryState.OFF)

        assertEquals(listOf("fetching span_ms=0.0 rx_bytes=na state_after=OFF"), lines)
    }
}
