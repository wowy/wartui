import Foundation
import Security
import WartuiCore

/// The binding's secret store: each API key as a Keychain item of its own, which stays on this
/// device.
///
/// An item can be read from the first unlock on, so a launch while the phone is locked still reads it.
///
/// A failure's detail is the step and the status code, never a key's text: the core logs a failed
/// save's detail. A failed read is logged here, since the core leaves its detail out.
nonisolated final class KeychainSecretStore: SecretStore {
  private let service: String
  private let log: any AppLog

  init(service: String, log: any AppLog) {
    self.service = service
    self.log = log
  }

  func get(key: String) throws -> String? {
    var query = item(key)
    query[kSecReturnData] = true
    query[kSecMatchLimit] = kSecMatchLimitOne
    var found: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &found)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = found as? Data,
      let text = String(data: data, encoding: .utf8)
    else {
      let detail = detail("reading \(key)", status == errSecSuccess ? errSecDecode : status)
      log.warn(detail)
      throw StoreFailure.Failed(detail: detail)
    }
    return text
  }

  func save(key: String, value: String?) throws {
    guard let value else { return try delete(key) }
    let stored: [CFString: Any] = [
      kSecValueData: Data(value.utf8),
      kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    ]
    var status = SecItemUpdate(item(key) as CFDictionary, stored as CFDictionary)
    if status == errSecItemNotFound {
      let added = item(key).merging(stored) { _, new in new }
      status = SecItemAdd(added as CFDictionary, nil)
    }
    guard status == errSecSuccess else {
      throw StoreFailure.Failed(detail: detail("saving \(key)", status))
    }
  }

  /// Nothing stored is nothing to delete.
  private func delete(_ key: String) throws {
    let status = SecItemDelete(item(key) as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw StoreFailure.Failed(detail: detail("deleting \(key)", status))
    }
  }

  private func item(_ key: String) -> [CFString: Any] {
    [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
      kSecAttrAccount: key,
      kSecAttrSynchronizable: false,
    ]
  }

  private func detail(_ step: String, _ status: OSStatus) -> String {
    "\(step) failed: \(NSError(domain: NSOSStatusErrorDomain, code: Int(status)).logKind)"
  }
}
