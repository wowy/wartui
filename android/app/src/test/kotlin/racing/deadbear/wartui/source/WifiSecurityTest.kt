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
                Arguments.of("[RSN-EAP-SUITE-B-192-GCMP-256][ESS]", WifiSecurity.WPA2_ENTERPRISE),
                Arguments.of("[WPA-EAP-TKIP][ESS]", WifiSecurity.WPA2_ENTERPRISE),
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
