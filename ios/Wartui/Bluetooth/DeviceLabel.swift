import Foundation

/// A device's name, made from the last two octets of its address, which it advertises.
nonisolated enum DeviceLabel {
  /// `wartui 44:C0`, the name the device itself advertises.
  static func name(_ octets: Data) -> String { "wartui \(key(octets))" }

  /// `44:C0`, as the binding names a device.
  static func key(_ octets: Data) -> String {
    octets.map { String(format: "%02X", $0) }.joined(separator: ":")
  }
}
