import Observation
import WartuiCore

/// Starts the app core only over settings that open.
///
/// Running on defaults in their place would drop the operator's excluded SSIDs and record the
/// networks they excluded. A reset is the way out: it sets the refused settings aside and starts on
/// defaults.
@Observable
final class SettingsGate {
  enum State {
    case opening
    /// The core runs, and this store follows it.
    case open(AppStore)
    /// The settings did not open, so no core runs.
    case refused(SettingsError)
  }

  private(set) var state = State.opening
  /// The last reset did not finish, so the settings are still refused.
  private(set) var resetFailed = false

  /// An open or a reset is under way. Each start is a core of its own, so a second call meanwhile
  /// must start none.
  @ObservationIgnored private var isWorking = false
  private let launch: any AppLaunch
  private let log: any AppLog

  init(launch: any AppLaunch, log: any AppLog) {
    self.launch = launch
    self.log = log
  }

  /// Opens the settings and starts the core. Does nothing once tried.
  func open() async {
    guard case .opening = state, !isWorking else { return }
    isWorking = true
    defer { isWorking = false }
    await start()
  }

  /// Sets the refused settings aside and starts on defaults. Does nothing unless they were refused.
  func reset() async {
    guard case .refused = state, !isWorking else { return }
    isWorking = true
    defer { isWorking = false }
    resetFailed = false
    do {
      try await Self.setSettingsAside(launch)
    } catch {
      log.warn("resetting the settings failed: \(error.logKind)")
      resetFailed = true
      return
    }
    await start()
  }

  /// Keeps what came of the start even when the caller was canceled meanwhile: a core that started
  /// must not be dropped.
  private func start() async {
    do throws(SettingsError) {
      state = .open(AppStore(core: try await Self.start(launch), log: log))
    } catch {
      state = .refused(error)
    }
  }

  // One short read of a file and the Keychain, once a launch, so it may hold a thread of the
  // cooperative pool.
  @concurrent private static func start(
    _ launch: any AppLaunch
  ) async throws(SettingsError) -> any AppCore {
    try launch.start()
  }

  @concurrent private static func setSettingsAside(_ launch: any AppLaunch) async throws {
    try launch.setSettingsAside()
  }
}
