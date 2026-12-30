import Foundation
import Testing
import WartuiCore

@testable import Wartui

/// The binding's own launch, over a temporary directory, and defaults and a Keychain service of the
/// test's.
struct BindingLaunchTests {
  private let suite = "test.\(UUID().uuidString)"

  /// A launch over `directory` and this test's own stores.
  private func launch(over directory: URL, caches: URL? = nil) -> BindingLaunch {
    let log = RecordingLog()
    return BindingLaunch(
      directory: directory, cacheDirectory: caches ?? directory.appending(path: "caches"),
      settings: DefaultsSettingsStore(suite: suite),
      secrets: KeychainSecretStore(service: suite, log: log), build: BuildInfo(info: [:]), log: log)
  }

  /// The core's first model for which `done` holds.
  private func model(
    of core: any AppCore, when done: (AppModel) -> Bool
  ) async throws -> AppModel {
    var shown = core.model()
    while !done(shown.value) {
      shown = try #require(await core.nextModel(after: shown.seq))
    }
    return shown.value
  }

  @Test func `captures go under the first directory and downloads in the second`() {
    let launch = launch(
      over: URL(filePath: "/example/kept"), caches: URL(filePath: "/example/caches"))

    #expect(launch.config.capturesDir == "/example/kept/captures")
    #expect(launch.config.dataDir == "/example/caches")
  }

  @Test func `live launch keeps captures in Application Support and downloads in Caches`() {
    let launch = BindingLaunch.live(log: RecordingLog())

    #expect(launch.directory == .applicationSupportDirectory)
    #expect(launch.config.capturesDir.hasSuffix("/Library/Application Support/captures"))
    #expect(launch.cacheDirectory == .cachesDirectory)
    #expect(launch.config.dataDir == URL.cachesDirectory.path(percentEncoded: false))
  }

  @Test func `requested launch is the live one when no argument asks for another`() {
    #expect(BindingLaunch.requested(log: RecordingLog()).directory == .applicationSupportDirectory)
  }

  // A Release build has no scratch store.
  #if DEBUG
    @Test func `scratch launch keeps every file in a temporary directory of its own`() {
      let first = BindingLaunch.scratch(log: RecordingLog())
      let second = BindingLaunch.scratch(log: RecordingLog())
      let temporary = URL.temporaryDirectory.path(percentEncoded: false)

      #expect(first.config.capturesDir.hasPrefix(temporary))
      #expect(first.config.dataDir.hasPrefix(temporary))
      #expect(first.directory != second.directory)
      #expect(first.cacheDirectory != second.cacheDirectory)
    }

    @Test func `scratch launch keeps its keys apart from another's`() throws {
      let first = BindingLaunch.scratch(log: RecordingLog())
      let key = "api-keys.wdgwars"
      defer { try? first.secrets.save(key: key, value: nil) }

      try first.secrets.save(key: key, value: "example")

      #expect(try BindingLaunch.scratch(log: RecordingLog()).secrets.get(key: key) == nil)
    }

    @Test func `scratch launch keeps its settings apart from another's and from the app's`() throws
    {
      let first = BindingLaunch.scratch(log: RecordingLog())
      let key = "device.serial"
      defer { try? first.settings.save(changes: [SettingChange(key: key, value: nil)]) }

      try first.settings.save(changes: [SettingChange(key: key, value: .text("example"))])

      #expect(try first.settings.get(key: key) == .text("example"))
      #expect(try BindingLaunch.scratch(log: RecordingLog()).settings.get(key: key) == nil)
      #expect(try BindingLaunch.live(log: RecordingLog()).settings.get(key: key) == nil)
    }
  #endif

  @Test func `start makes both directories when they are missing`() throws {
    try withTemporaryDirectory { parent in
      let kept = parent.appending(path: "kept")
      let caches = parent.appending(path: "caches")

      _ = launch(over: kept, caches: caches).start()

      #expect(FileManager.default.fileExists(atPath: kept.path(percentEncoded: false)))
      #expect(FileManager.default.fileExists(atPath: caches.path(percentEncoded: false)))
    }
  }

  /// The captures' directory does not exist until the first capture, and the empty state shows only
  /// once the core has read it without an error.
  @Test(.timeLimit(.minutes(1)))
  func `core reads an empty list of captures when none has run`() async throws {
    let directory = URL.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let core = launch(over: directory).start()

    try core.send(.captures(.refresh))
    let shown = try await model(of: core) { $0.captures.loaded }

    #expect(shown.captures.rows.isEmpty)
    #expect(shown.captures.error == nil)
  }

  /// Text in the list's place is what the store gives as it is, and the core cannot use.
  @Test(.timeLimit(.minutes(1)))
  func `unreadable excluded list locks Start until a new one is started`() async throws {
    let directory = URL.temporaryDirectory.appending(path: UUID().uuidString)
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer {
      try? FileManager.default.removeItem(at: directory)
      defaults.removePersistentDomain(forName: suite)
    }
    defaults.set("example", forKey: "excluded-ssids")
    let core = launch(over: directory).start()

    try core.send(.device(.simulate(nodes: 1)))
    let locked = try await model(of: core) { $0.stage == .idle && $0.scan.nodesOk == 1 }
    let reason = "the excluded ssids could not be read: start a new list in Settings"
    #expect(locked.scan.startLock.wifi?.text == reason)
    #expect(locked.scan.startLock.wifiBluetooth?.text == reason)
    #expect(defaults.string(forKey: "excluded-ssids") == "example")

    try core.send(.settings(.startNewExcluded))
    let asked = try await model(of: core) { $0.settings.newExcluded != nil }
    let ticket = try #require(asked.settings.newExcluded?.ticket)
    try core.send(.settings(.confirmNewExcluded(ticket: ticket)))
    let unlocked = try await model(of: core) { $0.settings.excludedLock == nil }

    #expect(unlocked.scan.startLock == StartLock(wifi: nil, wifiBluetooth: nil))
    #expect(unlocked.settings.faults.isEmpty)
    #expect(defaults.stringArray(forKey: "excluded-ssids") == [])
  }
}
