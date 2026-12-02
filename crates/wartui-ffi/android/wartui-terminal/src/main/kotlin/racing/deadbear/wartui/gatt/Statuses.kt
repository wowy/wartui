package racing.deadbear.wartui.gatt

/**
 * Android's GATT status numbers, as the link driver's kinds of failure.
 *
 * One number means two things: 8 answers a request as Insufficient Authorization, and ends a
 * link as a supervision timeout. So a request's failure and a link's end are read apart.
 */
object Statuses {
    const val SUCCESS = 0

    /** The peer's ATT Insufficient Authentication. */
    private const val INSUFFICIENT_AUTHENTICATION = 5

    /** The peer's ATT Insufficient Encryption. */
    private const val INSUFFICIENT_ENCRYPTION = 15

    private val requests = mapOf(
        2 to "read not permitted",
        3 to "write not permitted",
        INSUFFICIENT_AUTHENTICATION to "insufficient authentication",
        6 to "request not supported",
        8 to "insufficient authorization",
        13 to "invalid attribute length",
        INSUFFICIENT_ENCRYPTION to "insufficient encryption",
        133 to "the stack's general error",
        137 to "authentication failed",
        143 to "congested",
        257 to "failure",
    )

    private val ends = mapOf(
        SUCCESS to "this phone asked for it",
        8 to "the link timed out",
        19 to "the peer ended it",
        22 to "this phone ended it",
        62 to "the link was never established",
        133 to "the stack's general error",
        147 to "the connection timed out",
    )

    /**
     * Why a request that answered [status] failed. [keyMissing]: Android said the peer holds no
     * bond for this phone, which names the cause whatever the number.
     */
    fun request(what: String, status: Int, keyMissing: Boolean): RadioError {
        val text = "$what: ${words(requests, status)}"
        val kind = when {
            keyMissing -> RadioErrorKind.PEER_FORGOT_BOND
            status == INSUFFICIENT_AUTHENTICATION || status == INSUFFICIENT_ENCRYPTION -> RadioErrorKind.NOT_BONDED
            else -> RadioErrorKind.OTHER
        }
        return RadioError(kind, text)
    }

    /** Why a link that ended with [status] ended. */
    fun end(status: Int, keyMissing: Boolean): RadioError {
        val kind = if (keyMissing) RadioErrorKind.PEER_FORGOT_BOND else RadioErrorKind.DISCONNECTED
        return RadioError(kind, "the link ended: ${words(ends, status)}")
    }

    private fun words(names: Map<Int, String>, status: Int): String =
        names[status]?.let { "$it (GATT status $status)" } ?: "GATT status $status"
}
