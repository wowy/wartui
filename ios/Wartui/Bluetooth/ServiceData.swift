import CoreBluetooth
import Foundation

/// The service data in an advertisement, from the picker or a scan.
nonisolated enum ServiceData {
  /// Each entry by its UUID, as `UInt16.uuidString` spells it. An entry of another type is left
  /// out on its own, so it hides none of the others.
  static func read(_ advertisement: [AnyHashable: Any]) -> [String: Data] {
    let entries = advertisement[CBAdvertisementDataServiceDataKey] as? [AnyHashable: Any] ?? [:]
    var read: [String: Data] = [:]
    for (key, value) in entries {
      if let id = key as? CBUUID, let data = value as? Data { read[id.uuidString] = data }
    }
    return read
  }
}
