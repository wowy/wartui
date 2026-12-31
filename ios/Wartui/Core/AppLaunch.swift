import Foundation
import UIKit
import WartuiCore

/// Opening the settings and starting the app core over them.
///
/// It blocks on files and the Keychain, so `SettingsGate` calls it off the main actor.
nonisolated protocol AppLaunch: Sendable {
  func start() -> any AppCore
}

nonisolated extension HostForm {
  /// The form the core's lines name: "iPad" on an iPad, "phone" on an iPhone.
  init(idiom: UIUserInterfaceIdiom) {
    self = idiom == .pad ? .tablet : .phone
  }
}

/// `AppLaunch` over the binding, with the captures under one directory and what can be downloaded
/// again under another.
///
/// The core gets none of the phone's radios, location, health or USB: the app has no adapter for
/// any of them yet.
nonisolated struct BindingLaunch: AppLaunch {
  /// The captures.
  let directory: URL
  /// The territory cache and the firmware images, which can be downloaded again.
  let cacheDirectory: URL
  let settings: DefaultsSettingsStore
  let secrets: KeychainSecretStore
  let build: BuildInfo
  /// Whether this is an iPhone or an iPad, which the core's lines name.
  let form: HostForm
  let log: any AppLog

  /// The app's own files, settings, keys and build.
  static func live(form: HostForm, log: any AppLog) -> BindingLaunch {
    BindingLaunch(
      directory: .applicationSupportDirectory,
      cacheDirectory: .cachesDirectory,
      settings: DefaultsSettingsStore(),
      secrets: KeychainSecretStore(service: "racing.deadbear.wartui.api-keys", log: log),
      build: .current,
      form: form,
      log: log)
  }

  /// The launch this process was asked for: over the app's own files, unless a debug build's
  /// `-WartuiStore` argument asks for a scratch store.
  static func requested(form: HostForm, log: any AppLog) -> BindingLaunch {
    #if DEBUG
      // Any value will do, so a misspelled one never opens the operator's own settings.
      if UserDefaults.standard.string(forKey: "WartuiStore") != nil {
        return scratch(form: form, log: log)
      }
    #endif
    return live(form: form, log: log)
  }

  #if DEBUG
    /// Files, settings and keys of this launch's own, so a test over the real core neither reads nor
    /// changes what the simulator holds.
    static func scratch(form: HostForm, log: any AppLog) -> BindingLaunch {
      let name = UUID().uuidString
      let directory = URL.temporaryDirectory.appending(path: "scratch-\(name)")
      return BindingLaunch(
        directory: directory.appending(path: "kept"),
        cacheDirectory: directory.appending(path: "caches"),
        settings: DefaultsSettingsStore(suite: "racing.deadbear.wartui.scratch-\(name)"),
        secrets: KeychainSecretStore(
          service: "racing.deadbear.wartui.api-keys.scratch-\(name)", log: log),
        build: .current,
        form: form,
        log: log)
    }
  #endif

  /// What the core is started with.
  ///
  /// The phone's backups take the captures, since a capture cannot be made again. They leave out
  /// the temporary directory, which holds a share's and an upload's files, and Caches, which holds
  /// what can be downloaded again.
  ///
  /// The system purges Caches, and the core has a file open there while it reads or refreshes it.
  /// Apple's File System Programming Guide says a purge comes when disk space is very low and never
  /// while an app is running. Android may empty its cache under an open connection, so the Android
  /// app gives its files directory.
  var config: AppConfig {
    AppConfig(
      capturesDir: directory.appending(path: "captures").path(percentEncoded: false),
      tempDir: URL.temporaryDirectory.path(percentEncoded: false),
      dataDir: cacheDirectory.path(percentEncoded: false),
      build: HostBuild(
        hostVersion: build.version, hostCommit: build.commit, releaseTag: build.releaseTag),
      form: form,
      platform: .ios)
  }

  func start() -> any AppCore {
    // False when an earlier start set the sink, which then stays.
    _ = logTo(sink: SystemLogSink(), level: .info)
    // iOS makes no Application Support directory, and the core opens its files in both.
    for needed in [directory, cacheDirectory] {
      do {
        try FileManager.default.createDirectory(at: needed, withIntermediateDirectories: true)
      } catch {
        log.warn("making one of the app's directories failed: \(error.logKind)")
      }
    }

    do {
      return BindingAppCore(
        app: try WartuiCore.WartuiApp.start(
          config: config, radio: nil, settings: .open(store: settings, secrets: secrets),
          location: nil, health: nil))
    } catch {
      // Its one error is a missing temporary directory, which it checks for on Android alone.
      fatalError("the app core did not start: \(error.logKind)")
    }
  }
}
