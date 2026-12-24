package racing.deadbear.wartui.ui.map

import okhttp3.Call
import okhttp3.Request
import okhttp3.Response
import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.ValueSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.mock
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.core.InternalException

@ExtendWith(MockitoExtension::class)
class TerritoryCallsTest {
    @Mock private lateinit var others: Call.Factory

    @Mock private lateinit var reader: TerritoryTileReader

    @Mock private lateinit var log: AppLog

    private val lines = mutableListOf<String>()

    private fun calls() = TerritoryCalls(others, reader, log, BenchLog { lines += it() })

    private fun request(url: String) = Request.Builder().url(url).build()

    /** The tile 7/64/63 of revision 3, as MapLibre fills the template. */
    private val tileUrl =
        territoryTileUrl(3u)
            .replace("{z}", "7")
            .replace("{x}", "64")
            .replace("{y}", "63")

    /** The answer to [url], from a call run on this thread. No socket opens: the one interceptor never proceeds. */
    private fun answer(url: String = tileUrl): Response = calls().newCall(request(url)).execute()

    @Test
    fun `territory calls answer 200 with the tile's bytes when the core has some`() {
        whenever(reader.read(7u, 64u, 63u)).thenReturn(byteArrayOf(1, 2, 3))

        val answer = answer()

        assertEquals(200, answer.code)
        assertArrayEquals(byteArrayOf(1, 2, 3), answer.body.bytes())
        verifyNoInteractions(others)
    }

    @Test
    fun `territory calls answer 204 when the tile is empty`() {
        whenever(reader.read(7u, 64u, 63u)).thenReturn(ByteArray(0))

        val answer = answer()

        assertEquals(204, answer.code)
        assertEquals(0, answer.body.bytes().size)
    }

    @Test
    fun `territory calls answer 200 when the first read failed and the second does not`() {
        whenever(reader.read(7u, 64u, 63u)).thenReturn(null, byteArrayOf(1, 2, 3))

        val answer = answer()

        assertEquals(200, answer.code)
        assertArrayEquals(byteArrayOf(1, 2, 3), answer.body.bytes())
    }

    @Test
    fun `territory calls answer 200 when the library panics on the first read alone`() {
        whenever(reader.read(7u, 64u, 63u))
            .thenAnswer { throw InternalException("at 7/64/63") }
            .thenReturn(byteArrayOf(1, 2, 3))

        assertEquals(200, answer().code)
    }

    @Test
    fun `territory calls read an empty tile once`() {
        whenever(reader.read(7u, 64u, 63u)).thenReturn(ByteArray(0))

        answer()

        verify(reader, times(1)).read(7u, 64u, 63u)
    }

    @Test
    fun `territory calls answer 500 when both reads failed`() {
        whenever(reader.read(7u, 64u, 63u)).thenReturn(null)

        assertEquals(500, answer().code)
        verify(reader, times(2)).read(7u, 64u, 63u)
        // The core has logged why.
        verifyNoInteractions(log)
    }

    @Test
    fun `territory calls answer 500 and log the class once when the library panics`() {
        whenever(reader.read(7u, 64u, 63u)).thenAnswer { throw InternalException("at 7/64/63") }
        val calls = calls()

        val codes = List(2) { calls.newCall(request(tileUrl)).execute().code }

        assertEquals(listOf(500, 500), codes)
        val line = argumentCaptor<String>()
        verify(log, times(1)).warn(line.capture())
        assertEquals("WDGWars territory tile not read (InternalException)", line.firstValue)
    }

    @ParameterizedTest
    @ValueSource(
        strings = [
            "https://territories.invalid/",
            "https://territories.invalid/7/64/63.mvt",
            "https://territories.invalid/3/7/64/63",
            "https://territories.invalid/3/7/64/63.pbf",
            "https://territories.invalid/3/7/64/63.mvt/more",
            "https://territories.invalid/3/256/64/63.mvt",
            "https://territories.invalid/3/7/-1/63.mvt",
            "https://territories.invalid/3/7/64/y.mvt",
            "https://territories.invalid/r/7/64/63.mvt",
        ],
    )
    fun `territory calls answer 404 when the path names no tile`(url: String) {
        assertEquals(404, answer(url).code)
        verifyNoInteractions(reader, others)
    }

    @Test
    fun `territory calls hand a request to the other client when it names another host`() {
        val call = mock<Call>()
        whenever(others.newCall(any())).thenReturn(call)
        val request = request("https://tiles.example.org/planet/latest/7/64/63.mvt")

        assertSame(call, calls().newCall(request))

        verify(others).newCall(request)
        verifyNoInteractions(reader)
    }

    @Test
    fun `territory calls give the bench a tile's zoom time and size and not its place`() {
        whenever(reader.read(7u, 64u, 63u)).thenReturn(byteArrayOf(1, 2, 3))

        answer()

        val line = lines.single()
        assertTrue(Regex("""tile z=7 core_ms=\d+\.\d bytes=3""").matches(line), line)
        assertFalse(line.contains("63"), line)
    }
}
