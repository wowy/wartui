import Foundation
import Testing
import WartuiCore

@testable import Wartui

struct DefaultsSettingsStoreTests {
  /// Runs `work` over defaults no other test shares, and removes them after.
  private func withSuite(_ work: (String, UserDefaults) throws -> Void) throws {
    let suite = "test.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    try work(suite, defaults)
  }

  @Test func `get gives nil when nothing is stored`() throws {
    // `throws` is spelled out: the compiler does not see a `try` that only a macro holds.
    try withSuite { suite, _ throws in
      #expect(try DefaultsSettingsStore(suite: suite).get(key: "example") == nil)
    }
  }

  /// 1 and 0 beside true and false: the defaults hold all four as numbers.
  @Test(arguments: [
    StoredValue.flag(true), .flag(false), .number(1), .number(0), .number(.max),
    .text("example"), .text(""), .texts(["Example Home", "an example", "Example Home 2"]),
    .texts([]),
  ])
  func `another store gives back what was saved`(value: StoredValue) throws {
    try withSuite { suite, _ in
      try DefaultsSettingsStore(suite: suite).save(changes: [
        SettingChange(key: "example", value: value)
      ])

      #expect(try DefaultsSettingsStore(suite: suite).get(key: "example") == value)
    }
  }

  @Test func `save makes every change and leaves the other keys`() throws {
    try withSuite { suite, _ in
      let store = DefaultsSettingsStore(suite: suite)
      try store.save(changes: [
        SettingChange(key: "removed", value: .text("first")),
        SettingChange(key: "replaced", value: .text("first")),
        SettingChange(key: "kept", value: .text("first")),
      ])

      try store.save(changes: [
        SettingChange(key: "removed", value: nil),
        SettingChange(key: "replaced", value: .number(2)),
      ])

      #expect(try store.get(key: "removed") == nil)
      #expect(try store.get(key: "replaced") == .number(2))
      #expect(try store.get(key: "kept") == .text("first"))
    }
  }

  /// Never as nothing stored, which would record the networks the operator excluded.
  @Test(arguments: ["a mixed list", "a fraction", "a date"])
  func `get throws the step and the key when it holds a value of no kind`(what: String) throws {
    try withSuite { suite, defaults in
      let stored: Any =
        switch what {
        case "a mixed list": ["Example Home", 1]
        case "a fraction": 5.5
        default: Date.distantPast
        }
      defaults.set(stored, forKey: "excluded-ssids")

      let failure = #expect(throws: StoreFailure.self) {
        try DefaultsSettingsStore(suite: suite).get(key: "excluded-ssids")
      }

      #expect(failure == .Failed(detail: "reading excluded-ssids failed"))
    }
  }
}
