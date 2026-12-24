package racing.deadbear.wartui.ui.map

import okhttp3.Call
import okhttp3.Dispatcher
import okhttp3.HttpUrl
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import racing.deadbear.wartui.appcore.AppLog
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.appcore.benchMs
import racing.deadbear.wartui.core.InternalException
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.time.measureTimedValue

/** Reads one tile of the WDGWars territories, as [racing.deadbear.wartui.appcore.AppCore.territoryTile] does. */
fun interface TerritoryTileReader {
    /** The tile's bytes, empty for nothing to draw, null when it could not be read. Blocking. */
    fun read(
        z: UByte,
        x: UInt,
        y: UInt,
    ): ByteArray?
}

/** The host the territories' source names. `.invalid` is reserved never to resolve, and [TerritoryCalls] never asks. */
private const val TERRITORY_HOST = "territories.invalid"
private const val TILE_SUFFIX = ".mvt"

/** The URL template MapLibre asks for [revision]'s tiles by. The revision makes each one's URLs its own. */
internal fun territoryTileUrl(revision: ULong) = "https://$TERRITORY_HOST/$revision/{z}/{x}/{y}$TILE_SUFFIX"

/**
 * MapLibre's HTTP client: the territories' tiles are answered here from the core, by [reader], and
 * every other request goes to [others].
 *
 * MapLibre takes a vector tile only from a URL, so the app answers one itself. Those calls run on a
 * client of their own, whose one interceptor never proceeds, so none reaches the network. Nor does
 * one take a slot of [others]' dispatcher, whose limits a streets keep narrows and whose queue it
 * waits on, or a line of its request log.
 *
 * A read that fails is tried once more here, then answered with a 500. MapLibre drops a tile's
 * request with its first answer and asks for no failed tile again while it stays in view, so a 500
 * leaves a hole until the tile leaves the view or the revision moves. An [InternalException], a panic
 * in the library, is a failed read too: OkHttp throws an interceptor's unchecked exception on, and the
 * app would crash.
 *
 * No line names a URL: a tile's address says where the map looks. [bench] takes each tile's zoom,
 * time and size.
 */
internal class TerritoryCalls(
    private val others: Call.Factory,
    private val reader: TerritoryTileReader,
    private val log: AppLog,
    private val bench: BenchLog = NoBenchLog,
) : Call.Factory {
    /** Whether a panic was logged: one that repeats would log a line for every tile of a view. */
    private val told = AtomicBoolean()

    private val territories =
        OkHttpClient
            .Builder()
            .dispatcher(
                Dispatcher().apply {
                    maxRequests = IN_FLIGHT
                    maxRequestsPerHost = IN_FLIGHT
                },
            ).addInterceptor(Interceptor { answer(it.request()) })
            .build()

    override fun newCall(request: Request): Call = (if (request.url.host == TERRITORY_HOST) territories else others).newCall(request)

    private fun answer(request: Request): Response {
        val tile = tileOf(request.url) ?: return response(request, NOT_FOUND, "Not Found")
        val (bytes, took) = measureTimedValue { read(tile) ?: read(tile) }
        if (bytes == null) return response(request, SERVER_ERROR, "Not Read")
        bench.line { "tile z=${tile.z} core_ms=${took.benchMs()} bytes=${bytes.size}" }
        return if (bytes.isEmpty()) response(request, NO_CONTENT, "No Content") else response(request, OK, "OK", bytes)
    }

    private fun read(tile: Address): ByteArray? =
        try {
            reader.read(tile.z, tile.x, tile.y)
        } catch (error: InternalException) {
            if (told.compareAndSet(false, true)) log.warn("WDGWars territory tile not read (${error::class.simpleName})")
            null
        }

    private fun response(
        request: Request,
        code: Int,
        message: String,
        bytes: ByteArray = ByteArray(0),
    ): Response =
        Response
            .Builder()
            .request(request)
            .protocol(Protocol.HTTP_1_1)
            .code(code)
            .message(message)
            .body(bytes.toResponseBody(MVT))
            .build()

    private class Address(
        val z: UByte,
        val x: UInt,
        val y: UInt,
    )

    private companion object {
        /** The most tiles read at once: a view holds about that many, and each read is short. */
        const val IN_FLIGHT = 8
        const val OK = 200
        const val NO_CONTENT = 204
        const val NOT_FOUND = 404
        const val SERVER_ERROR = 500
        val MVT = "application/vnd.mapbox-vector-tile".toMediaType()

        /** The tile [url] names, as [territoryTileUrl] writes it; null when it is none. */
        fun tileOf(url: HttpUrl): Address? {
            val segments = url.pathSegments
            if (segments.size != 4) return null
            val (revision, z, x, file) = segments
            if (revision.toULongOrNull() == null || !file.endsWith(TILE_SUFFIX)) return null
            return Address(
                z = z.toUByteOrNull() ?: return null,
                x = x.toUIntOrNull() ?: return null,
                y = file.removeSuffix(TILE_SUFFIX).toUIntOrNull() ?: return null,
            )
        }
    }
}
