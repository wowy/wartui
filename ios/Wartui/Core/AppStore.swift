import Observation
import WartuiCore

/// The latest model, for every screen, and the way their intents reach the core.
@Observable
final class AppStore {
  private(set) var model: AppModel

  @ObservationIgnored private var seq: UInt64
  private let core: any AppCore
  private let log: any AppLog

  init(core: any AppCore, log: any AppLog = SystemLog()) {
    let first = core.model()
    model = first.value
    seq = first.seq
    self.core = core
    self.log = log
  }

  /// Follows the core's models until it shuts down or the task is canceled. A later call goes on
  /// from the last model shown.
  func follow() async {
    while !Task.isCancelled, let next = await core.nextModel(after: seq) {
      seq = next.seq
      model = next.value
    }
  }

  /// Sends the operator's intent. The core refuses one only once it has shut down, which leaves
  /// nothing to tell the operator, so a refusal goes to the log.
  ///
  /// The line names the intent's tab alone: an intent's own text can be an API key.
  func send(_ intent: WartuiIntent) {
    do {
      try core.send(intent)
    } catch {
      log.warn("sending the core an intent from \(intent.tabName) failed: \(error.logKind)")
    }
  }
}

nonisolated extension WartuiIntent {
  fileprivate var tabName: String {
    switch self {
    case .device: "Device"
    case .scan: "Scan"
    case .map: "Map"
    case .captures: "Captures"
    case .settings: "Settings"
    }
  }
}
