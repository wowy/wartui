import Foundation
import Testing
import UIKit
import WartuiCore

@testable import Wartui

/// The binding's own launch, over a temporary directory and a Keychain service of the test's.
struct BindingLaunchTests {
  @Test func `captures go under the first directory and downloads in the second`() {
    let log = RecordingLog()
    let launch = BindingLaunch(
      directory: URL(filePath: "/example/kept"), cacheDirectory: URL(filePath: "/example/caches"),
      secrets: KeychainSecretStore(service: "test.\(UUID().uuidString)", log: log),
      build: BuildInfo(info: [:]), form: .phone, log: log)

    #expect(launch.config.capturesDir == "/example/kept/captures")
    #expect(launch.config.dataDir == "/example/caches")
  }

  @Test func `live launch keeps captures in Application Support and downloads in Caches`() {
    let launch = BindingLaunch.live(form: .phone, log: RecordingLog())

    #expect(launch.directory == .applicationSupportDirectory)
    #expect(launch.config.capturesDir.hasSuffix("/Library/Application Support/captures"))
    #expect(launch.cacheDirectory == .cachesDirectory)
    #expect(launch.config.dataDir == URL.cachesDirectory.path(percentEncoded: false))
  }

  @Test(arguments: [HostForm.phone, .tablet])
  func `launch gives the core its form and iOS`(form: HostForm) {
    let config = BindingLaunch.live(form: form, log: RecordingLog()).config

    #expect(config.form == form)
    #expect(config.platform == .ios)
  }

  @Test func `form is a tablet on an iPad and a phone on an iPhone`() {
    #expect(HostForm(idiom: .pad) == .tablet)
    #expect(HostForm(idiom: .phone) == .phone)
  }

  @Test func `requested launch is the live one when no argument asks for another`() {
    #expect(
      BindingLaunch.requested(form: .phone, log: RecordingLog()).directory
        == .applicationSupportDirectory)
  }

  // A Release build has no scratch store.
  #if DEBUG
    @Test func `scratch launch keeps every file in a temporary directory of its own`() {
      let first = BindingLaunch.scratch(form: .phone, log: RecordingLog())
      let second = BindingLaunch.scratch(form: .phone, log: RecordingLog())
      let temporary = URL.temporaryDirectory.path(percentEncoded: false)

      #expect(first.config.capturesDir.hasPrefix(temporary))
      #expect(first.config.dataDir.hasPrefix(temporary))
      #expect(first.directory != second.directory)
      #expect(first.cacheDirectory != second.cacheDirectory)
    }

    @Test func `scratch launch keeps its keys apart from another's`() throws {
      let first = BindingLaunch.scratch(form: .phone, log: RecordingLog())
      defer { try? first.secrets.clear() }

      try first.secrets.save(text: "example")

      #expect(try BindingLaunch.scratch(form: .phone, log: RecordingLog()).secrets.load() == nil)
    }
  #endif

  @Test func `start makes both directories when they are missing`() throws {
    try withTemporaryDirectory { parent in
      let log = RecordingLog()
      let kept = parent.appending(path: "kept")
      let caches = parent.appending(path: "caches")
      let launch = BindingLaunch(
        directory: kept, cacheDirectory: caches,
        secrets: KeychainSecretStore(service: "test.\(UUID().uuidString)", log: log),
        build: BuildInfo(info: [:]), form: .phone, log: log)

      _ = try launch.start()

      #expect(FileManager.default.fileExists(atPath: kept.path(percentEncoded: false)))
      #expect(FileManager.default.fileExists(atPath: caches.path(percentEncoded: false)))
    }
  }

  @Test func `reset saves the old file aside, clears the keys and starts on defaults`() throws {
    try withTemporaryDirectory { directory in
      let log = RecordingLog()
      let secrets = KeychainSecretStore(service: "test.\(UUID().uuidString)", log: log)
      defer { try? secrets.clear() }
      let launch = BindingLaunch(
        directory: directory, cacheDirectory: directory.appending(path: "caches"),
        secrets: secrets, build: BuildInfo(info: [:]), form: .phone, log: log)
      let file = directory.appending(path: "wartui.toml")
      let malformed = "excluded-ssids = [\"example-ssid\n"
      try malformed.write(to: file, atomically: true, encoding: .utf8)
      try secrets.save(text: "[api-keys]\nwdgwars = \"example-key\"\n")

      #expect(throws: SettingsError.self) { try launch.start() }
      #expect(log.lines == ["opening the settings failed: WartuiCore.SettingsError 1"])

      try launch.setSettingsAside()

      #expect(!FileManager.default.fileExists(atPath: file.path(percentEncoded: false)))
      #expect(
        try String(contentsOf: directory.appending(path: "wartui.toml.bad"), encoding: .utf8)
          == malformed)
      #expect(try secrets.load() == nil)
      #expect(try launch.start().model().value.link.line.text == "no device")
    }
  }

  @Test func `reset replaces the file an earlier one saved aside`() throws {
    try withTemporaryDirectory { directory in
      let log = RecordingLog()
      let secrets = KeychainSecretStore(service: "test.\(UUID().uuidString)", log: log)
      let launch = BindingLaunch(
        directory: directory, cacheDirectory: directory.appending(path: "caches"),
        secrets: secrets, build: BuildInfo(info: [:]), form: .phone, log: log)
      let aside = directory.appending(path: "wartui.toml.bad")
      try "older".write(to: aside, atomically: true, encoding: .utf8)
      try "newer".write(
        to: directory.appending(path: "wartui.toml"), atomically: true, encoding: .utf8)

      try launch.setSettingsAside()

      #expect(try String(contentsOf: aside, encoding: .utf8) == "newer")
    }
  }

  /// The captures' directory does not exist until the first capture, and the empty state shows only
  /// once the core has read it without an error.
  @Test(.timeLimit(.minutes(1)))
  func `core reads an empty list of captures when none has run`() async throws {
    let directory = URL.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let log = RecordingLog()
    let secrets = KeychainSecretStore(service: "test.\(UUID().uuidString)", log: log)
    let core = try BindingLaunch(
      directory: directory, cacheDirectory: directory.appending(path: "caches"),
      secrets: secrets, build: BuildInfo(info: [:]), form: .phone, log: log
    ).start()

    try core.send(.captures(.refresh))
    var shown = core.model()
    while !shown.value.captures.loaded {
      shown = try #require(await core.nextModel(after: shown.seq))
    }

    #expect(shown.value.captures.rows.isEmpty)
    #expect(shown.value.captures.error == nil)
  }
}
