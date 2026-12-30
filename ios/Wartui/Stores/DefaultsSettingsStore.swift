import Foundation
import WartuiCore

/// The binding's settings store over the app's defaults, each setting a value under its own key.
///
/// It logs nothing. The core logs a setting that did not read, by its key, and a stored value or a
/// change printed here would show an excluded SSID or a device's address.
nonisolated final class DefaultsSettingsStore: SettingsStore {
  /// The defaults' name, or nil for the app's own. The store holds the name and not the
  /// `UserDefaults`, which is not `Sendable`.
  private let suite: String?

  init(suite: String? = nil) {
    self.suite = suite
  }

  /// What is stored, as it is stored: a kind the setting does not take is the core's to refuse.
  func get(key: String) throws -> StoredValue? {
    let step = "reading \(key)"
    guard let stored = try defaults(for: step).object(forKey: key) else { return nil }
    if let text = stored as? String { return .text(text) }
    if let texts = stored as? [String] { return .texts(texts) }
    if let number = stored as? NSNumber {
      // The defaults hold a switch as a number too, and only its type tells the two apart.
      if CFGetTypeID(number) == CFBooleanGetTypeID() { return .flag(number.boolValue) }
      if let whole = Int64(exactly: number) { return .number(whole) }
    }
    throw StoreFailure.Failed(detail: "\(step) failed")
  }

  /// Makes the changes one after another. `UserDefaults` has no transaction to put them in, and no
  /// setter of its own can fail.
  func save(changes: [SettingChange]) throws {
    let defaults = try defaults(for: "saving the settings")
    for change in changes {
      switch change.value {
      case .flag(let isOn)?: defaults.set(isOn, forKey: change.key)
      case .number(let number)?: defaults.set(number, forKey: change.key)
      case .text(let text)?: defaults.set(text, forKey: change.key)
      case .texts(let texts)?: defaults.set(texts, forKey: change.key)
      case nil: defaults.removeObject(forKey: change.key)
      }
    }
  }

  private func defaults(for step: String) throws -> UserDefaults {
    guard let suite else { return .standard }
    guard let defaults = UserDefaults(suiteName: suite) else {
      throw StoreFailure.Failed(detail: "\(step) failed")
    }
    return defaults
  }
}
