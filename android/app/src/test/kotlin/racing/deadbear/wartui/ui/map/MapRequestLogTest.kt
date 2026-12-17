package racing.deadbear.wartui.ui.map

import okhttp3.Interceptor
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.ValueSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.verify
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppLog

@ExtendWith(MockitoExtension::class)
class MapRequestLogTest {
    @Mock private lateinit var chain: Interceptor.Chain

    @Mock private lateinit var log: AppLog

    private fun fetch(url: String): Request {
        val request =
            Request
                .Builder()
                .url(url)
                .header("User-Agent", "MapLibre")
                .build()
        whenever(chain.request()).thenReturn(request)
        val sent = argumentCaptor<Request>()
        whenever(chain.proceed(any())).thenAnswer { call ->
            Response
                .Builder()
                .request(call.getArgument(0))
                .protocol(Protocol.HTTP_1_1)
                .code(200)
                .message("OK")
                .build()
        }
        MapRequestLog("wartui/0.0.0", log).intercept(chain)
        verify(chain).proceed(sent.capture())
        return sent.firstValue
    }

    @ParameterizedTest
    @ValueSource(
        strings = [
            "https://tiles.example.org/planet/20260101_000000_pt/3/1/2.pbf",
            "https://tiles.example.org/planet/latest/3/1/2.pbf",
        ],
    )
    fun `map request log names kind and host when a tile is fetched`(url: String) {
        fetch(url)

        val line = argumentCaptor<String>()
        verify(log).info(line.capture())
        assertEquals("map request: tile from tiles.example.org", line.firstValue)
        // A tile's z/x/y says where the map looked.
        assertFalse(line.firstValue.contains("3/1/2"))
    }

    @Test
    fun `map request log names glyphs when fonts are fetched`() {
        fetch("https://tiles.example.org/fonts/Noto%20Sans%20Regular/0-255.pbf")

        verify(log).info("map request: glyphs from tiles.example.org")
    }

    @Test
    fun `map request log sends the app user agent when a request is sent`() {
        val sent = fetch("https://tiles.example.org/planet/latest/3/1/2.pbf")

        assertEquals("wartui/0.0.0", sent.header("User-Agent"))
    }
}
