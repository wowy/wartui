import Foundation
import Security
import WartuiCore

/// The binding's secret store: the API keys' text, as one Keychain item that stays on this device.
///
/// The item can be read from the first unlock on. A save of the settings writes the keys too, and a
/// capture may save them with the phone locked.
///
/// A failure's detail is the step and the status code, never a text: the core logs a failed save's
/// detail. A failed read is logged here, since the binding drops its detail.
nonisolated final class KeychainSecretStore: SecretStore {
  private let service: String
  private let log: any AppLog

  init(service: String, log: any AppLog) {
    self.service = service
    self.log = log
  }

  func load() throws -> String? {
    var query = item
    query[kSecReturnData] = true
    query[kSecMatchLimit] = kSecMatchLimitOne
    var found: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &found)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = found as? Data,
      let text = String(data: data, encoding: .utf8)
    else {
      let detail = detail("reading the API keys", status == errSecSuccess ? errSecDecode : status)
      log.warn(detail)
      throw StoreFailure.Failed(detail: detail)
    }
    return text
  }

  func save(text: String) throws {
    let value: [CFString: Any] = [
      kSecValueData: Data(text.utf8),
      kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    ]
    var status = SecItemUpdate(item as CFDictionary, value as CFDictionary)
    if status == errSecItemNotFound {
      let added = item.merging(value) { _, new in new }
      status = SecItemAdd(added as CFDictionary, nil)
    }
    guard status == errSecSuccess else {
      throw StoreFailure.Failed(detail: detail("saving the API keys", status))
    }
  }

  /// Deletes the item, for a reset. Nothing stored is nothing to delete.
  func clear() throws {
    let status = SecItemDelete(item as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw StoreFailure.Failed(detail: detail("deleting the API keys", status))
    }
  }

  private var item: [CFString: Any] {
    [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
      kSecAttrAccount: "api-keys",
      kSecAttrSynchronizable: false,
    ]
  }

  private func detail(_ step: String, _ status: OSStatus) -> String {
    "\(step) failed: \(NSError(domain: NSOSStatusErrorDomain, code: Int(status)).logKind)"
  }
}
