import Foundation
import Testing
import WartuiCore

@testable import Wartui

struct KeychainSecretStoreTests {
  /// Runs `work` over a service no other test shares, and deletes its item after.
  private func withStore(_ work: (KeychainSecretStore) throws -> Void) throws {
    let store = KeychainSecretStore(service: "test.\(UUID().uuidString)", log: RecordingLog())
    defer { try? store.clear() }
    try work(store)
  }

  @Test func `load gives nil when nothing is stored`() throws {
    // `throws` is spelled out: the compiler does not see a `try` that only a macro holds.
    try withStore { store throws in
      #expect(try store.load() == nil)
    }
  }

  @Test func `load gives back what was saved`() throws {
    try withStore { store in
      try store.save(text: "example")

      #expect(try store.load() == "example")
    }
  }

  @Test func `save replaces what was stored`() throws {
    try withStore { store in
      try store.save(text: "first")
      try store.save(text: "second")

      #expect(try store.load() == "second")
    }
  }

  @Test func `clear deletes the item, and does nothing when there is none`() throws {
    try withStore { store in
      try store.save(text: "example")

      try store.clear()
      try store.clear()

      #expect(try store.load() == nil)
    }
  }
}
