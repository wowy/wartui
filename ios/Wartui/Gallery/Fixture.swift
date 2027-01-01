#if DEBUG
  import Foundation

  /// A screen a debug build opens at launch, named by its `-WartuiFixture NAME` argument.
  ///
  /// `tools/ios/previews.sh` keeps its own list of these names, and `WartuiTests` fails when the
  /// two differ.
  nonisolated enum Fixture: String, CaseIterable, Identifiable, Sendable {
    case colors = "gallery-colors"
    case type = "gallery-type"
    case styles = "gallery-styles"
    case chart2D = "gallery-chart-2d"
    case chart3D = "gallery-chart-3d"
    case shellDevice = "shell-device"
    case shellScan = "shell-scan"
    case shellMap = "shell-map"
    case shellCaptures = "shell-captures"
    case shellSettings = "shell-settings"
    case devicePaired = "device-paired"
    case deviceConnecting = "device-connecting"
    case deviceProblem = "device-problem"
    case deviceNotice = "device-notice"
    case deviceSimulated = "device-simulated"
    case deviceConnected = "device-connected"
    case deviceSky = "device-sky"
    case deviceNode = "device-node"
    case deviceSettings = "device-settings"
    case deviceSettingsChanged = "device-settings-changed"
    case deviceSettingsForget = "device-settings-forget"
    case scanIdle = "scan-idle"
    case scanWaiting = "scan-waiting"
    case scanRunning = "scan-running"
    case scanRunningWifi = "scan-running-wifi"
    case scanLinkDown = "scan-link-down"
    case scanStopping = "scan-stopping"
    case scanSummary = "scan-summary"
    case scanListUnreadable = "scan-list-unreadable"
    case settingsListUnreadable = "settings-list-unreadable"
    case settingsNewList = "settings-new-list"

    var id: Self { self }

    /// What a launch asked for.
    enum Request: Equatable, Sendable {
      case none
      case fixture(Fixture)
      /// A name no fixture has.
      case unknown(String)

      init(name: String?) {
        self =
          switch name {
          case nil: .none
          case let name?: Fixture(rawValue: name).map(Request.fixture) ?? .unknown(name)
          }
      }
    }

    /// The request in this launch's arguments, which `UserDefaults` reads `-NAME VALUE` pairs from.
    static var requested: Request {
      Request(name: UserDefaults.standard.string(forKey: "WartuiFixture"))
    }
  }
#endif
