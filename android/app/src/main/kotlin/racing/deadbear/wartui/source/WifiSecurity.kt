package racing.deadbear.wartui.source

import racing.deadbear.wartui.core.WifiSecurity

/**
 * An access point's security on the node's ladder, read from Android's description of it: its
 * bracketed tokens, such as `[WPA2-PSK-CCMP][RSN-PSK-CCMP][ESS]`.
 *
 * Android's string never crosses into a sighting: the export quotes the stored token, so every
 * source stores the node's vocabulary (`docs/sources.md` § "Kinds of sighting"). The rungs follow
 * the node's `classify` (`crates/wartui-proto/src/beacon.rs`) in its order, so a network reads the
 * same whichever receiver heard it. A key counts only by its whole name in Android's terms, so
 * `EAP-FILS-SHA256` is not 802.1X. OWE reads [WifiSecurity.UNDEFINED], as the node gives it, and
 * the open BSS of an OWE transition pair reads [WifiSecurity.OPEN].
 *
 * A WPA or RSN element whose key management has no rung, such as FILS or DPP alone, reads
 * [WifiSecurity.UNDEFINED] too, as the node gives it: the design's rule for a mode the vocabulary
 * lacks. Android writes `?` for AKMs 11, 20, 22 and 23 (Suite B, PSK-SHA384 and the 802.1X SHA-384
 * pair), so a network that names only one of those reads [WifiSecurity.UNDEFINED] here, where the
 * node reads it onto a rung.
 */
fun securityOf(capabilities: String): WifiSecurity {
    val seen = Seen()
    TOKEN.findAll(capabilities).forEach { seen.add(it.groupValues[1]) }
    return seen.classify()
}

/** A bracketed token's text. */
private val TOKEN = Regex("""\[([^\]]*)]""")

/** One cipher's name, with the key width that `CCMP` and `GCMP` may carry. */
private const val CIPHER = """(?:None|(?:CCMP|GCMP)(?:-\d+)?|TKIP|SMS4|\?)"""

/**
 * A token's trailing cipher list, which Android writes after its keys: `-CCMP+TKIP`. Stock Android
 * writes `CCMP` and a Galaxy Z Flip 8 `CCMP-128`, so a key width is part of the cipher's name.
 */
private val CIPHERS = Regex("""-$CIPHER(?:\+$CIPHER)*$""")

/** The key managements the node's ladder has a rung for, grouped as `classify` reads them. */
private enum class Family { PSK, EAP, SAE, OWE }

/** Android's key names (`InformationElementUtil.keyManagementToString`), and `EAP` from older releases. */
private val FAMILIES: Map<String, Family> =
    mapOf(
        "PSK" to Family.PSK,
        "FT/PSK" to Family.PSK,
        "PSK-SHA256" to Family.PSK,
        "FT/PSK-SHA384" to Family.PSK,
        "EAP" to Family.EAP,
        "EAP/SHA1" to Family.EAP,
        "FT/EAP" to Family.EAP,
        "EAP/SHA256" to Family.EAP,
        "EAP_SUITE_B_192" to Family.EAP,
        "EAP-FT-SHA384" to Family.EAP,
        "SAE" to Family.SAE,
        "FT/SAE" to Family.SAE,
        "SAE_EXT_KEY" to Family.SAE,
        "FT/SAE_EXT_KEY" to Family.SAE,
        "OWE" to Family.OWE,
    )

/** The key Android writes for the open BSS of an OWE transition pair, which carries no RSN element. */
private const val OWE_TRANSITION = "OWE_TRANSITION"

/** What the tokens name, in the node's terms: legacy WPA, and RSN, which Android writes `WPA2` or `RSN`. */
private class Seen {
    var wapi = false
    var wep = false
    var wpa = false
    var rsn = false

    /** The families each protocol's tokens name: a family is only ever added beside its protocol's flag. */
    val wpaKeys = mutableSetOf<Family>()
    val rsnKeys = mutableSetOf<Family>()

    fun add(token: String) {
        val protocol = token.substringBefore('-')
        val keys =
            token
                .substringAfter('-', missingDelimiterValue = "")
                .replace(CIPHERS, "")
                .split('+')
        if (keys == listOf(OWE_TRANSITION)) return
        val families = keys.mapNotNull { FAMILIES[it] }
        when (protocol) {
            "WAPI" -> {
                wapi = true
            }

            "WEP" -> {
                wep = true
            }

            "WPA" -> {
                wpa = true
                wpaKeys += families
            }

            "WPA2", "RSN" -> {
                rsn = true
                rsnKeys += families
            }

            // `[ESS]`, `[IBSS]`, `[WPS]`, `[MFPC]` and the rest say nothing of the security.
            else -> {}
        }
    }

    fun classify(): WifiSecurity {
        val wpaPsk = Family.PSK in wpaKeys
        val rsnPsk = Family.PSK in rsnKeys
        return when {
            wapi -> WifiSecurity.WAPI_PSK

            Family.OWE in rsnKeys -> WifiSecurity.UNDEFINED

            Family.SAE in rsnKeys -> if (rsnPsk) WifiSecurity.WPA2_WPA3_PSK else WifiSecurity.WPA3_PSK

            // A legacy WPA 802.1X element beside an RSN one is not enterprise: the RSN one is negotiated.
            Family.EAP in rsnKeys || (Family.EAP in wpaKeys && !rsn) -> WifiSecurity.WPA2_ENTERPRISE

            wpaPsk && rsnPsk -> WifiSecurity.WPA_WPA2_PSK

            rsnPsk -> WifiSecurity.WPA2_PSK

            wpaPsk -> WifiSecurity.WPA_PSK

            wep -> WifiSecurity.WEP

            // A WPA or RSN token whose key management the ladder has no rung for.
            wpa || rsn -> WifiSecurity.UNDEFINED

            else -> WifiSecurity.OPEN
        }
    }
}
