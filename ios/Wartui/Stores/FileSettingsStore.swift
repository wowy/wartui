import Foundation
import WartuiCore

/// The binding's settings store over a file, `wartui.toml` in the app's own storage.
///
/// A read that fails is logged here, since the binding keeps no store's words for it. A save's is
/// logged by the core, from the detail thrown.
nonisolated final class FileSettingsStore: SettingsStore {
  private let file: URL
  private let log: any AppLog

  init(file: URL, log: any AppLog) {
    self.file = file
    self.log = log
  }

  func load() throws -> String? {
    do {
      return try String(contentsOf: file, encoding: .utf8)
    } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
      return nil
    } catch {
      let detail = detail("reading", error)
      log.warn(detail)
      throw StoreFailure.Failed(detail: detail)
    }
  }

  /// Replaces the file whole or not at all.
  ///
  /// A text with an API key stays out of backups and cannot be read while the phone is locked. One
  /// without can, from the first unlock on, since a capture may save the settings with the phone
  /// locked. With the Keychain's store beside this one, the text never holds a key.
  func save(text: String, secret: Bool) throws {
    do {
      try FileManager.default.createDirectory(
        at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
      try Data(text.utf8).write(
        to: file,
        options: [
          .atomic,
          secret ? .completeFileProtection : .completeFileProtectionUntilFirstUserAuthentication,
        ])
      // After the write, which replaces the file and so its attributes.
      var written = file
      var values = URLResourceValues()
      values.isExcludedFromBackup = secret
      try written.setResourceValues(values)
    } catch {
      throw StoreFailure.Failed(detail: detail("writing", error))
    }
  }

  func place() -> String { file.path(percentEncoded: false) }

  /// The step and the error's kind, never its text: the core logs a failed save's detail.
  private func detail(_ step: String, _ error: any Error) -> String {
    "\(step) \(file.lastPathComponent) failed: \(error.logKind)"
  }
}
