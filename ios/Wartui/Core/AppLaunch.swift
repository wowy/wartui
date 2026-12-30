import Foundation
import WartuiCore

/// Opening the settings and starting the app core over them, and what a reset does first.
///
/// Both calls block on files and the Keychain, so `SettingsGate` makes them off the main actor.
nonisolated protocol AppLaunch: Sendable {
  func start() throws(SettingsError) -> any AppCore

  /// Saves the settings file aside and clears the stored API keys.
  func setSettingsAside() throws
}

/// `AppLaunch` over the binding, with everything the app keeps under one directory.
///
/// The core gets none of the phone's radios, location, health or USB: the app has no adapter for
/// any of them yet.
nonisolated struct BindingLaunch: AppLaunch {
  private static let settingsName = "wartui.toml"

  let directory: URL
  let secrets: KeychainSecretStore
  let build: BuildInfo
  let log: any AppLog

  /// The app's own files, keys and build.
  static func live(log: any AppLog) -> BindingLaunch {
    BindingLaunch(
      directory: .applicationSupportDirectory,
      secrets: KeychainSecretStore(service: "racing.deadbear.wartui.api-keys", log: log),
      build: .current,
      log: log)
  }

  private var settingsFile: URL { directory.appending(path: Self.settingsName) }

  func start() throws(SettingsError) -> any AppCore {
    // False when an earlier start set the sink, which then stays.
    _ = logTo(sink: SystemLogSink(), level: .info)
    // iOS makes no Application Support directory, and the core opens its files in it.
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    } catch {
      log.warn("making the app's directory failed: \(error.logKind)")
    }

    let settings: Settings
    do {
      settings = try Settings.open(
        store: FileSettingsStore(file: settingsFile, log: log), secrets: secrets)
    } catch let error as SettingsError {
      log.warn("opening the settings failed: \(error.logKind)")
      throw error
    } catch {
      fatalError("the binding threw what it does not declare: \(error.logKind)")
    }

    // The phone's backups take the captures, since a capture cannot be made again. They leave out
    // the temporary directory, which holds a share's and an upload's files.
    do {
      return BindingAppCore(
        app: try WartuiCore.WartuiApp.start(
          config: AppConfig(
            capturesDir: directory.appending(path: "captures").path(percentEncoded: false),
            tempDir: URL.temporaryDirectory.path(percentEncoded: false),
            dataDir: directory.path(percentEncoded: false),
            build: HostBuild(
              hostVersion: build.version, hostCommit: build.commit, releaseTag: build.releaseTag)),
          radio: nil, settings: settings, location: nil, health: nil))
    } catch {
      // Its one error is a missing temporary directory, which it checks for on Android alone.
      fatalError("the app core did not start: \(error.logKind)")
    }
  }

  func setSettingsAside() throws {
    let files = FileManager.default
    let file = settingsFile.path(percentEncoded: false)
    if files.fileExists(atPath: file) {
      let aside = file + ".bad"
      if files.fileExists(atPath: aside) { try files.removeItem(atPath: aside) }
      try files.moveItem(atPath: file, toPath: aside)
    }
    try secrets.clear()
  }
}
