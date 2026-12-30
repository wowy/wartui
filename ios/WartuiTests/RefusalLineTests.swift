import Testing
import WartuiCore

@testable import Wartui

struct RefusalLineTests {
  @Test func `line says the settings could not be read when the read failed`() {
    #expect(RefusalLine.line(for: .Read(place: "example")) == "They could not be read.")
  }

  @Test func `line says where when the settings are malformed at a known place`() {
    #expect(
      RefusalLine.line(for: .Malformed(place: "example", detail: "line 4, column 9"))
        == "They are not valid settings: line 4, column 9")
  }

  @Test func `line says only that when the settings are malformed at no known place`() {
    #expect(
      RefusalLine.line(for: .Malformed(place: "example", detail: nil))
        == "They are not valid settings.")
  }

  @Test(arguments: [
    (BrokenRule.gpsRate(99), "gps.rate-hz = 99 is outside the receiver's rates"),
    (.forgottenMac, "device.mac is set while device.remember = false, which forgets it"),
    (.forgottenSerial, "device.serial is set while device.remember = false, which forgets it"),
    (
      .forgottenBluetoothAddress,
      "device.bluetooth-address is set while device.remember = false, which forgets it"
    ),
    (.emptySsid, "excluded-ssids: an entry is empty"),
    (.longSsid("example-ssid"), "excluded-ssids: \"example-ssid\" is longer than an SSID holds"),
    (.listedSsid("example-ssid"), "excluded-ssids: \"example-ssid\" is listed twice"),
  ])
  func `line names the rule when the settings break one`(rule: BrokenRule, words: String) {
    #expect(
      RefusalLine.line(for: .Invalid(place: "example", reason: rule))
        == "They break a rule: \(words)")
  }

  @Test(arguments: [
    SettingsError.Read(place: "example"),
    .Malformed(place: "example", detail: nil),
    .Invalid(place: "example", reason: .emptySsid),
  ])
  func `place is the store's name whatever the error`(error: SettingsError) {
    #expect(error.place == "example")
  }
}
