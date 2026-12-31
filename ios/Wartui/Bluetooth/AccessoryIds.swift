import Foundation

/// The two octets of each device set up, by its accessory's identifier, over the app's defaults.
///
/// iOS lists an accessory with no service data, so what a device advertised is kept from when it
/// was picked. It logs nothing: the octets name a device.
nonisolated struct AccessoryIds: Sendable {
  /// The defaults' name, or nil for the app's own. It holds the name and not the `UserDefaults`,
  /// which is not `Sendable`.
  private let suite: String?

  init(suite: String? = nil) {
    self.suite = suite
  }

  func octets(for accessory: UUID) -> Data? { defaults?.data(forKey: key(accessory)) }

  func save(_ octets: Data, for accessory: UUID) { defaults?.set(octets, forKey: key(accessory)) }

  func remove(_ accessory: UUID) { defaults?.removeObject(forKey: key(accessory)) }

  private func key(_ accessory: UUID) -> String { "accessory-octets.\(accessory.uuidString)" }

  private var defaults: UserDefaults? {
    guard let suite else { return .standard }
    return UserDefaults(suiteName: suite)
  }
}
