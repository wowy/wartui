package racing.deadbear.wartui.gatt

import racing.deadbear.wartui.core.RadioError
import racing.deadbear.wartui.core.RadioErrorKind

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

    private val requests =
        mapOf(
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

    private val ends =
        mapOf(
            // The driver reports no end it asked for, since a closing link's end goes unreported.
            // Android 13 gives this for an end the peer asked for.
            SUCCESS to "Android gave no reason",
            8 to "the link timed out",
            19 to "the peer ended it",
            22 to "this phone ended it",
            62 to "the link was never established",
            133 to "the stack's general error",
            147 to "the connection timed out",
            // Android 17 gives this for an end the peer asked for and for one its own security
            // made, where earlier ones gave the controller's reason.
            257 to "Android gave no reason",
        )

    /** Android's `ScanCallback` errors, which are numbered apart from GATT's. */
    private val scans =
        mapOf(
            1 to "a scan is already running",
            2 to "the app could not register with Bluetooth",
            3 to "Android's internal error",
            4 to "this phone cannot run the scan",
            5 to "Bluetooth is out of scanners: close other apps that scan",
            6 to "Android lets an app start five scans in 30 seconds: wait, then try again",
        )

    /**
     * What the operator reads when the peer holds no bond for this phone. It carries the fix,
     * as the words for Bluetooth being off or not allowed do: a command prints only these. The
     * fix leads, since it is what the operator acts on.
     */
    const val FORGOTTEN =
        "remove the device in Android's Bluetooth settings, then pair again inside its " +
            "pairing window: the device has no pairing with this phone"

    /**
     * The ends Android names as a timeout. A link lost to range ends so even while it pairs, and
     * Android saying so is better evidence than a pairing that failed alongside.
     */
    private val TIMEOUTS = setOf(8, 62, 147)

    /** Whether a link that ended with [status] timed out, by Android's account. */
    fun timedOut(status: Int): Boolean = status in TIMEOUTS

    /**
     * Why a request that answered [status] failed. [keyMissing]: Android said the peer holds no
     * bond for this phone, which names the cause whatever the number. [pairingFailed]: a pairing
     * with a peer Android held no bond for failed, and no bond was made since, which the number
     * cannot say. Android said so, or the link ended as the phone subscribed. It is read before
     * statuses 5 and 15: on a phone that holds no bond the link is unencrypted,
     * so either is the attribute asking for encryption, which every unpaired phone meets, and the
     * failed pairing is what ended the try. `NOT_BONDED` is the device's answer to a phone that
     * did encrypt. The text keeps the number, for the log: the library words the operator's line
     * from the kind.
     */
    fun request(
        what: String,
        status: Int,
        keyMissing: Boolean,
        pairingFailed: Boolean,
    ): RadioError {
        if (keyMissing) return RadioError(RadioErrorKind.PEER_FORGOT_BOND, FORGOTTEN)
        if (pairingFailed) {
            return RadioError(RadioErrorKind.PAIRING_FAILED, "the pairing failed, and so did $what: ${words(requests, status)}")
        }
        val bonding = status == INSUFFICIENT_AUTHENTICATION || status == INSUFFICIENT_ENCRYPTION
        val kind = if (bonding) RadioErrorKind.NOT_BONDED else RadioErrorKind.OTHER
        return RadioError(kind, "$what: ${words(requests, status)}")
    }

    /**
     * Why [what] failed when the operator declined Android's pairing request: the pairing made no
     * bond, and the link stayed up. [status] is what Android answered [what] with, if it did. The
     * text is for the log: the library words the operator's line from the kind.
     */
    fun pairingNotAccepted(
        what: String,
        status: Int?,
    ): RadioError {
        val answer = if (status == null) "Android did not answer $what" else "$what failed: ${words(requests, status)}"
        return RadioError(RadioErrorKind.PAIRING_NOT_ACCEPTED, "the pairing made no bond and the link stayed up; $answer")
    }

    /**
     * Why a link that ended with [status] ended, as [request] reads [keyMissing] and
     * [pairingFailed]. An end Android names as a timeout is not the pairing's, whichever way the
     * pairing failed.
     */
    fun end(
        status: Int,
        keyMissing: Boolean,
        pairingFailed: Boolean,
    ): RadioError {
        if (keyMissing) return RadioError(RadioErrorKind.PEER_FORGOT_BOND, FORGOTTEN)
        val ended = "the link ended: ${words(ends, status)}"
        if (pairingFailed && !timedOut(status)) {
            return RadioError(RadioErrorKind.PAIRING_FAILED, "the pairing failed, and $ended")
        }
        return RadioError(RadioErrorKind.DISCONNECTED, ended)
    }

    /** Why a scan Android refused with [code], after taking the call, did not run. */
    fun scan(code: Int): RadioError {
        val why = scans[code]?.let { "$it (scan error $code)" } ?: "scan error $code"
        return RadioError(RadioErrorKind.OTHER, "Android refused the scan: $why")
    }

    private fun words(
        names: Map<Int, String>,
        status: Int,
    ): String = names[status]?.let { "$it (GATT status $status)" } ?: "GATT status $status"
}
