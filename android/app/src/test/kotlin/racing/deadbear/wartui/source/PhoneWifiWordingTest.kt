package racing.deadbear.wartui.source

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.ValueSource
import org.w3c.dom.Element
import java.io.File
import javax.xml.parsers.DocumentBuilderFactory

/**
 * The phone Wi-Fi lines name what the operator sees in the phone's settings, never an API, a
 * permission or a chip (`docs/sources.md` § "What a source says about itself").
 */
class PhoneWifiWordingTest {
    @ParameterizedTest
    @ValueSource(
        strings = [
            "settings_phone_wifi",
            "settings_phone_wifi_hint",
            "settings_phone_wifi_throttled",
            "throttle_line",
            "throttle_hidden",
            "throttle_open_developer_options",
            "throttle_open_about_phone",
            "throttle_not_now",
        ],
    )
    fun `phone wifi line names no api when shown`(name: String) {
        val text = string(name)

        assertTrue(text.isNotBlank(), name)
        assertEquals(emptyList<String>(), JARGON.filter { it.containsMatchIn(text) }.map { it.pattern }, text)
    }

    private fun string(name: String): String {
        val strings = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(File("src/main/res/values/strings.xml"))
        val nodes = strings.getElementsByTagName("string")
        return (0 until nodes.length)
            .map { nodes.item(it) as Element }
            .single { it.getAttribute("name") == name }
            .textContent
    }

    private companion object {
        val JARGON =
            listOf(
                "WifiManager",
                "startScan",
                "ScanResult",
                "ACCESS_",
                "NEARBY_WIFI",
                "isScanThrottleEnabled",
                "throttleEnabled",
                // Lowercase is the operator's word, as in `excluded ssids`.
                "\\bSSID",
                "\\bBSSID",
                "\\bESP32",
                "\\b(C5|C6|P4)\\b",
                "\\bCH343\\b",
            ).map(::Regex)
    }
}
