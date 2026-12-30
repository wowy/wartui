import Foundation
import Testing
import WartuiCore

@testable import Wartui

struct FileSettingsStoreTests {
  private let log = RecordingLog()

  @Test func `load gives nil when no file exists`() throws {
    // `throws` is spelled out: the compiler does not see a `try` that only a macro holds.
    try withTemporaryDirectory { directory throws in
      let store = FileSettingsStore(file: directory.appending(path: "wartui.toml"), log: log)

      #expect(try store.load() == nil)
      #expect(log.lines.isEmpty)
    }
  }

  @Test func `load gives back what was saved when the directory did not exist`() throws {
    try withTemporaryDirectory { directory in
      let file = directory.appending(path: "Application Support/wartui.toml")
      let store = FileSettingsStore(file: file, log: log)

      try store.save(text: "first", secret: false)
      try store.save(text: "second", secret: false)

      #expect(try store.load() == "second")
      #expect(store.place() == file.path(percentEncoded: false))
    }
  }

  /// The file's protection is not checked: a simulator gives every file the same one.
  @Test(arguments: [true, false])
  func `save keeps the file out of backups only when it holds a secret`(secret: Bool) throws {
    try withTemporaryDirectory { directory in
      let file = directory.appending(path: "wartui.toml")
      let store = FileSettingsStore(file: file, log: log)
      try store.save(text: "before", secret: !secret)

      try store.save(text: "after", secret: secret)

      let values = try file.resourceValues(forKeys: [.isExcludedFromBackupKey])
      #expect(values.isExcludedFromBackup == secret)
    }
  }

  /// A directory in the file's place fails both, as a file that cannot be read or replaced does.
  @Test func `store fails with the step and the error's kind when the file cannot be used`() throws
  {
    try withTemporaryDirectory { directory in
      let file = directory.appending(path: "wartui.toml")
      try FileManager.default.createDirectory(
        at: file.appending(path: "child"), withIntermediateDirectories: true)
      let store = FileSettingsStore(file: file, log: log)

      let unread = #expect(throws: StoreFailure.self) { try store.load() }
      let unsaved = #expect(throws: StoreFailure.self) {
        try store.save(text: "example", secret: false)
      }

      #expect(unread == .Failed(detail: "reading wartui.toml failed: NSCocoaErrorDomain 256"))
      #expect(unsaved == .Failed(detail: "writing wartui.toml failed: NSCocoaErrorDomain 512"))
      #expect(log.lines == ["reading wartui.toml failed: NSCocoaErrorDomain 256"])
    }
  }
}
