import Foundation
import WartuiCore

/// What the refusal screen says of a settings error, by its kind. None of it is the error's text.
nonisolated enum RefusalLine {
  static func line(for error: SettingsError) -> String {
    switch error {
    case .Read:
      String(localized: "They could not be read.")
    case .Malformed(_, let place?):
      String(localized: "They are not valid settings: \(place)")
    case .Malformed(_, nil):
      String(localized: "They are not valid settings.")
    case .Invalid(_, let rule):
      String(localized: "They break a rule: \(line(for: rule))")
    }
  }

  /// The settings' own names stand as the file spells them.
  private static func line(for rule: BrokenRule) -> String {
    switch rule {
    case .gpsRate(let rate):
      String(localized: "gps.rate-hz = \(Int(rate)) is outside the receiver's rates")
    case .forgottenMac:
      String(localized: "device.mac is set while device.remember = false, which forgets it")
    case .forgottenSerial:
      String(localized: "device.serial is set while device.remember = false, which forgets it")
    case .forgottenBluetoothAddress:
      String(
        localized:
          "device.bluetooth-address is set while device.remember = false, which forgets it")
    case .emptySsid:
      String(localized: "excluded-ssids: an entry is empty")
    case .longSsid(let ssid):
      String(localized: "excluded-ssids: \"\(ssid)\" is longer than an SSID holds")
    case .listedSsid(let ssid):
      String(localized: "excluded-ssids: \"\(ssid)\" is listed twice")
    }
  }
}

nonisolated extension SettingsError {
  /// Where the settings are kept, by the store's name for it.
  var place: String {
    switch self {
    case .Read(let place), .Malformed(let place, _), .Invalid(let place, _): place
    }
  }
}
