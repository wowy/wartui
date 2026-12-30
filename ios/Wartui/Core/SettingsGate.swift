import Observation

/// Opens the settings and starts the app core over them, once.
@Observable
final class SettingsGate {
  enum State {
    case opening
    /// The core runs, and this store follows it.
    case open(AppStore)
  }

  private(set) var state = State.opening

  /// Each start is a core of its own, so a second call must start none.
  @ObservationIgnored private var hasStarted = false
  private let launch: any AppLaunch
  private let log: any AppLog

  init(launch: any AppLaunch, log: any AppLog) {
    self.launch = launch
    self.log = log
  }

  /// Opens the settings and starts the core. Does nothing once called.
  ///
  /// It keeps the core that started even when the caller was canceled meanwhile: one must not be
  /// dropped.
  func open() async {
    guard !hasStarted else { return }
    hasStarted = true
    state = .open(AppStore(core: await Self.start(launch), log: log))
  }

  // One short read of the defaults and the Keychain, once a launch, so it may hold a thread of the
  // cooperative pool.
  @concurrent private static func start(_ launch: any AppLaunch) async -> any AppCore {
    launch.start()
  }
}
