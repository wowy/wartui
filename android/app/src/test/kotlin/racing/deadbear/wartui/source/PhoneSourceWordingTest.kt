package racing.deadbear.wartui.source

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
import org.junit.jupiter.params.provider.ValueSource
import org.w3c.dom.Element
import java.io.File
import javax.xml.parsers.DocumentBuilderFactory

/**
 * The lines about the phone's own radios, and the permissions they need, name what the operator
 * sees in the phone's settings, never an API, a permission's own name or a chip
 * (`docs/sources.md` § "What a source says about itself").
 */
class PhoneSourceWordingTest {
    @ParameterizedTest
    @ValueSource(
        strings = [
            "settings_phone_wifi",
            "settings_phone_wifi_hint",
            "settings_phone_wifi_throttled",
            "settings_phone_bluetooth",
            "settings_phone_bluetooth_hint",
            "settings_phone_cell",
            "settings_phone_cell_hint",
            "scan_summary_cells",
            "scan_summary_cell_sightings",
            "throttle_line",
            "throttle_hidden",
            "throttle_open_developer_options",
            "throttle_open_about_phone",
            "throttle_not_now",
            "location_why",
            "bluetooth_why",
            "device_allow_bluetooth",
            "device_allow_precise_location",
            "scan_bluetooth_not_allowed",
            "device_turn_on_location",
        ],
    )
    fun `phone source line names no api when shown`(name: String) {
        val text = string(name).textContent

        assertTrue(text.isNotBlank(), name)
        assertEquals(emptyList<String>(), JARGON.filter { it.containsMatchIn(text) }.map { it.pattern }, text)
    }

    /** The operator approved these word for word. */
    @ParameterizedTest
    @CsvSource(
        delimiter = '|',
        value = [
            "bluetooth_why | With Bluetooth enabled, the app finds the Wartui device and links to it over Bluetooth, " +
                "and can record the Bluetooth devices the phone hears during a wardrive. Android asks about this as " +
                "Nearby devices. You may connect to the device over USB without it.",
            "location_why | This app requires Precise location permission in order to scan for Bluetooth devices, " +
                "hear cell towers, and record location data during a wardrive. Choosing the Approximate option is not enough.",
            "settings_phone_bluetooth_hint | In a WIFI + BT capture, the phone scans Bluetooth, and with a device every node " +
                "scans Wi-Fi. With no device, WIFI + BT needs this on. Takes effect the next time you start a capture.",
            "scan_bluetooth_not_allowed | The app does not have permission to use Bluetooth. No Bluetooth devices will be recorded.",
        ],
    )
    fun `phone source line reads as approved when shown`(
        name: String,
        text: String,
    ) = assertEquals(text, string(name).textContent)

    @Test
    fun `location message sets precise alone in bold when shown`() {
        val bold = string("location_why").getElementsByTagName("b")

        assertEquals(listOf("Precise"), (0 until bold.length).map { bold.item(it).textContent })
    }

    @Test
    fun `cell count reads as an estimate when shown`() {
        val items = resource("plurals", "scan_cells").getElementsByTagName("item")

        assertEquals(listOf("~%1$,d cell", "~%1$,d cells"), (0 until items.length).map { items.item(it).textContent })
    }

    private fun string(name: String): Element = resource("string", name)

    private fun resource(
        kind: String,
        name: String,
    ): Element {
        val strings = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(File("src/main/res/values/strings.xml"))
        val nodes = strings.getElementsByTagName(kind)
        return (0 until nodes.length)
            .map { nodes.item(it) as Element }
            .single { it.getAttribute("name") == name }
    }

    private companion object {
        val JARGON =
            listOf(
                "WifiManager",
                "TelephonyManager",
                "CellInfo",
                "\\b(MCC|MNC|LAC|TAC|ARFCN)\\b",
                "\\b(GSM|WCDMA|LTE|NR)\\b",
                "BluetoothLeScanner",
                "startScan",
                "ScanResult",
                "ACCESS_",
                "BLUETOOTH_",
                "NEARBY_WIFI",
                "neverForLocation",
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
