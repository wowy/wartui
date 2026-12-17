package racing.deadbear.wartui.source

import racing.deadbear.wartui.core.WifiSecurity

/**
 * An access point's security on the node's ladder, read from Android's description of it: its
 * bracketed tokens, such as `[WPA2-PSK-CCMP][RSN-PSK-CCMP][ESS]`.
 *
 * Android's string never crosses into a sighting: the export quotes the stored token, so every
 * source stores the node's vocabulary (`docs/sources.md` § "Kinds of sighting"). The rungs follow
 * the node's `classify` (`crates/wartui-proto/src/beacon.rs`) in its order, so a network reads the
 * same whichever receiver heard it. OWE reads [WifiSecurity.UNDEFINED], as the node gives it.
 *
 * A WPA or RSN element whose key management has no rung, such as FILS or DPP alone, reads
 * [WifiSecurity.UNDEFINED] too, the design's rule for a mode the vocabulary lacks. The node's
 * ladder reads such an element by its privacy bit instead, as WEP or open; #803 brings the two
 * together.
 */
fun securityOf(capabilities: String): WifiSecurity {
    val seen = Seen()
    TOKEN.findAll(capabilities).forEach { seen.add(it.groupValues[1]) }
    return seen.classify()
}

/** A bracketed token's text. */
private val TOKEN = Regex("""\[([^\]]*)]""")

/** What the tokens name, in the node's terms: legacy WPA, and RSN, which Android writes `WPA2` or `RSN`. */
private class Seen {
    var wapi = false
    var wep = false
    var wpa = false
    var wpaPsk = false
    var wpaEap = false
    var rsn = false
    var rsnPsk = false
    var rsnEap = false
    var rsnSae = false
    var rsnOwe = false

    fun add(token: String) {
        val protocol = token.substringBefore('-')
        val keys = token.substringAfter('-', missingDelimiterValue = "")
        when (protocol) {
            "WAPI" -> {
                wapi = true
            }

            "WEP" -> {
                wep = true
            }

            "WPA" -> {
                wpa = true
                wpaPsk = wpaPsk || "PSK" in keys
                wpaEap = wpaEap || "EAP" in keys
            }

            "WPA2", "RSN" -> {
                rsn = true
                rsnPsk = rsnPsk || "PSK" in keys
                rsnEap = rsnEap || "EAP" in keys
                rsnSae = rsnSae || "SAE" in keys
                rsnOwe = rsnOwe || "OWE" in keys
            }

            // `[ESS]`, `[IBSS]`, `[WPS]`, `[MFPC]` and the rest say nothing of the security.
            else -> {
                Unit
            }
        }
    }

    fun classify(): WifiSecurity =
        when {
            wapi -> WifiSecurity.WAPI_PSK

            rsn && rsnOwe -> WifiSecurity.UNDEFINED

            rsn && rsnSae -> if (rsnPsk) WifiSecurity.WPA2_WPA3_PSK else WifiSecurity.WPA3_PSK

            // A legacy WPA 802.1X element beside an RSN one is not enterprise: the RSN one is negotiated.
            (rsn && rsnEap) || (wpa && wpaEap && !rsn) -> WifiSecurity.WPA2_ENTERPRISE

            wpa && wpaPsk && rsn && rsnPsk -> WifiSecurity.WPA_WPA2_PSK

            rsn && rsnPsk -> WifiSecurity.WPA2_PSK

            wpa && wpaPsk -> WifiSecurity.WPA_PSK

            wep -> WifiSecurity.WEP

            // A WPA or RSN token whose key management the ladder has no rung for.
            wpa || rsn -> WifiSecurity.UNDEFINED

            else -> WifiSecurity.OPEN
        }
}
