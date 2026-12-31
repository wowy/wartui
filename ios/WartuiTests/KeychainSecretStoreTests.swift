import Foundation
import Testing
import WartuiCore

@testable import Wartui

struct KeychainSecretStoreTests {
  private static let keys = ["api-keys.wdgwars", "api-keys.wigle-name", "api-keys.wigle-token"]
  private let key = keys[0]

  /// Runs `work` over a service no other test shares, and deletes its items after.
  private func withStore(_ work: (KeychainSecretStore) throws -> Void) throws {
    let store = KeychainSecretStore(service: "test.\(UUID().uuidString)", log: RecordingLog())
    defer { for key in Self.keys { try? store.save(key: key, value: nil) } }
    try work(store)
  }

  @Test func `get gives nil when nothing is stored`() throws {
    // `throws` is spelled out: the compiler does not see a `try` that only a macro holds.
    try withStore { store throws in
      #expect(try store.get(key: key) == nil)
    }
  }

  @Test func `get gives back what was saved`() throws {
    try withStore { store in
      try store.save(key: key, value: "example")

      #expect(try store.get(key: key) == "example")
    }
  }

  @Test func `save replaces what was stored`() throws {
    try withStore { store in
      try store.save(key: key, value: "first")
      try store.save(key: key, value: "second")

      #expect(try store.get(key: key) == "second")
    }
  }

  @Test func `save of nil deletes the item, and does nothing when there is none`() throws {
    try withStore { store in
      try store.save(key: key, value: "example")

      try store.save(key: key, value: nil)
      try store.save(key: key, value: nil)

      #expect(try store.get(key: key) == nil)
    }
  }

  @Test func `save of nil leaves the other keys`() throws {
    try withStore { store in
      for key in Self.keys { try store.save(key: key, value: "example \(key)") }

      try store.save(key: key, value: nil)

      #expect(
        try Self.keys.map(store.get)
          == [nil, "example api-keys.wigle-name", "example api-keys.wigle-token"])
    }
  }
}
