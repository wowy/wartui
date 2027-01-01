package racing.deadbear.wartui.source

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.Arguments
import org.junit.jupiter.params.provider.MethodSource
import racing.deadbear.wartui.core.WifiSecurity
import java.util.stream.Stream

class WifiSecurityTest {
    @ParameterizedTest(name = "\"{0}\" reads {1}")
    @MethodSource("capabilities")
    fun `security of reads node ladder when given android capabilities`(
        capabilities: String,
        expected: WifiSecurity,
    ) {
        assertEquals(expected, securityOf(capabilities))
    }

    private companion object {
        @JvmStatic
        fun capabilities(): Stream<Arguments> =
            Stream.of(
                Arguments.of("[WPA2-PSK-CCMP][RSN-PSK-CCMP][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[RSN-PSK-CCMP][ESS][WPS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[WPA2-FT/PSK-CCMP][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[RSN-SAE-CCMP][ESS][MFPR][MFPC]", WifiSecurity.WPA3_PSK),
                Arguments.of("[RSN-SAE_EXT_KEY-GCMP-256][ESS]", WifiSecurity.WPA3_PSK),
                Arguments.of("[RSN-PSK+SAE-CCMP][ESS][MFPC]", WifiSecurity.WPA2_WPA3_PSK),
                Arguments.of("[WPA-PSK-TKIP][WPA2-PSK-CCMP][ESS]", WifiSecurity.WPA_WPA2_PSK),
                Arguments.of("[WPA-PSK-TKIP+CCMP][ESS]", WifiSecurity.WPA_PSK),
                Arguments.of("[WPA2-EAP/SHA1-CCMP][RSN-EAP/SHA1-CCMP][ESS]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[RSN-EAP_SUITE_B_192-GCMP-256][ESS]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[WPA2-EAP/SHA256-CCMP][RSN-EAP/SHA256-CCMP][ESS][MFPR][MFPC]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[WPA2-FT/EAP-CCMP][RSN-FT/EAP-CCMP][ESS]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[WPA2-EAP-FT-SHA384-GCMP-256][RSN-EAP-FT-SHA384-GCMP-256][ESS]", WifiSecurity.WPA2_ENTERPRISE),
                // `EAP` is plain 802.1X as older Android releases write it.
                Arguments.of("[WPA-EAP-TKIP][ESS]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[WPA-EAP/SHA1-TKIP][ESS]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[WPA2-FT/PSK-CCMP][RSN-FT/PSK-CCMP][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[WPA2-FT/PSK-SHA384-GCMP-256][RSN-FT/PSK-SHA384-GCMP-256][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[RSN-PSK-SHA256-CCMP][ESS]", WifiSecurity.WPA2_PSK),
                // A list of ciphers after the key.
                Arguments.of("[RSN-PSK-CCMP+TKIP][ESS]", WifiSecurity.WPA2_PSK),
                // A Galaxy Z Flip 8 writes the cipher's key width.
                Arguments.of("[WPA2-PSK-CCMP-128][RSN-PSK-CCMP-128][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[RSN-SAE-CCMP-128][ESS][MFPR][MFPC]", WifiSecurity.WPA3_PSK),
                Arguments.of("[WPA2-PSK-CCMP-128][RSN-PSK+SAE-CCMP-128][ESS][MFPC]", WifiSecurity.WPA2_WPA3_PSK),
                Arguments.of("[WPA2-EAP/SHA1-CCMP-128][RSN-EAP/SHA1-CCMP-128][ESS][PASSPOINT]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[RSN-PSK-CCMP-128+TKIP][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[RSN-PSK-SHA256-CCMP-128][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[RSN-EAP-FILS-SHA256-CCMP-128][ESS]", WifiSecurity.UNDEFINED),
                // Android writes `?` for a cipher it has no name for, GCMP-128 among them.
                Arguments.of("[RSN-SAE-?][ESS]", WifiSecurity.WPA3_PSK),
                Arguments.of("[RSN-OWE_TRANSITION-?][ESS]", WifiSecurity.OPEN),
                Arguments.of("[RSN-FT/SAE_EXT_KEY-GCMP-256][ESS]", WifiSecurity.WPA3_PSK),
                Arguments.of("[WPA2-PSK-CCMP][RSN-PSK+SAE_EXT_KEY-CCMP][ESS]", WifiSecurity.WPA2_WPA3_PSK),
                // Android's `?` for AKM 11, 20, 22 or 23, which the node reads onto a rung.
                Arguments.of("[RSN-?-CCMP][ESS]", WifiSecurity.UNDEFINED),
                // FILS names `EAP` but is not 802.1X on the node's ladder.
                Arguments.of("[RSN-EAP-FILS-SHA256-CCMP][ESS]", WifiSecurity.UNDEFINED),
                Arguments.of("[RSN-EAP-FILS-SHA384+DPP-GCMP-256][ESS]", WifiSecurity.UNDEFINED),
                // The open BSS of an OWE transition pair carries no RSN element.
                Arguments.of("[RSN-OWE_TRANSITION-CCMP][ESS]", WifiSecurity.OPEN),
                // The RSN element is negotiated over a legacy WPA one's 802.1X.
                Arguments.of("[WPA-EAP-TKIP][WPA2-PSK-CCMP][ESS]", WifiSecurity.WPA2_PSK),
                Arguments.of("[RSN-OWE-CCMP][ESS]", WifiSecurity.UNDEFINED),
                // OWE outranks SAE, as on the node.
                Arguments.of("[RSN-SAE+OWE-CCMP][ESS]", WifiSecurity.UNDEFINED),
                Arguments.of("[WAPI-PSK-SMS4][ESS]", WifiSecurity.WAPI_PSK),
                Arguments.of("[WAPI-CERT-SMS4][ESS]", WifiSecurity.WAPI_PSK),
                Arguments.of("[WEP][ESS]", WifiSecurity.WEP),
                Arguments.of("[ESS]", WifiSecurity.OPEN),
                Arguments.of("[IBSS]", WifiSecurity.OPEN),
                Arguments.of("", WifiSecurity.OPEN),
                Arguments.of("[RSN-DPP-CCMP][ESS]", WifiSecurity.UNDEFINED),
            )
    }
}
