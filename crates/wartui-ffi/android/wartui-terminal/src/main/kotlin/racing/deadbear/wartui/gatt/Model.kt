package racing.deadbear.wartui.gatt

/*
 * The names and shapes of `wartui-ffi`'s Kotlin binding (`racing.deadbear.wartui.core`), so
 * `GattDriver` moves to an app that loads the library by changing its imports. The terminal app
 * runs wartui as a program and loads no library, so it declares them here.
 */

/** What kind of failure a [RadioError] is. */
enum class RadioErrorKind {
    NO_ADAPTER,
    NOT_BONDED,
    DISCONNECTED,
    NO_SERVICE,
    POWERED_OFF,
    UNAUTHORIZED,
    PEER_FORGOT_BOND,
    OTHER,
}

/** A radio call that failed: what the link driver acts on, and the stack's words. */
data class RadioError(
    val kind: RadioErrorKind,
    val text: String,
)

/** A device the phone heard or lists. [peer] is its address. */
class Heard(
    val peer: String,
    val id: ByteArray?,
    val name: String?,
    val live: Boolean,
)

/** The answer to one request. */
sealed class Completion {
    object Done : Completion()

    data class Recalled(
        val known: Boolean,
    ) : Completion()

    data class Known(
        val bridges: List<Heard>,
    ) : Completion()

    data class Connected(
        val made: Boolean,
    ) : Completion()

    data class Failed(
        val error: RadioError,
    ) : Completion()
}

/** The link service's UUIDs, as `link_uuids()` gives them. [id] is a 16-bit UUID. */
data class LinkUuids(
    val service: String,
    val up: String,
    val down: String,
    val id: UShort,
)

/** What the library asks of the phone's Bluetooth: the binding's `RadioDriver`. */
interface RadioDriver {
    fun pairsOnConnect(): Boolean

    fun recall(
        request: ULong,
        key: String,
    )

    fun known(request: ULong)

    fun startScan(request: ULong)

    fun stopScan()

    fun connect(
        request: ULong,
        peer: String,
    )

    fun abandon(peer: String)

    fun discover(
        request: ULong,
        peer: String,
    )

    fun subscribe(
        request: ULong,
        peer: String,
    )

    fun mtu(peer: String): UShort

    fun write(
        request: ULong,
        peer: String,
        bytes: ByteArray,
        withResponse: Boolean,
    )

    fun isConnected(peer: String): Boolean

    fun close(
        peer: String,
        unsubscribe: Boolean,
    )
}

/** Where a driver reports: the four methods of the binding's `Radio` that a driver calls. */
interface RadioSink {
    fun completed(
        request: ULong,
        outcome: Completion,
    )

    fun heard(device: Heard)

    fun notified(
        peer: String,
        bytes: ByteArray,
    )

    fun dropped(
        peer: String,
        error: RadioError,
    )
}
