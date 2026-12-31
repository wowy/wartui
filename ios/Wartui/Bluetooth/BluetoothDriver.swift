import Dispatch
import Foundation
import WartuiCore

/// The phone's Bluetooth for the app core: the accessory picker, which finds and pairs a device.
///
/// Its executor is the queue iOS calls it back on. So the core's calls and iOS's events run one at a
/// time in the order they came, with no hop between the two. A binding call hops onto the queue and
/// returns at once.
actor BluetoothDriver {
  /// What a request does, once it may.
  typealias Work = @Sendable (isolated BluetoothDriver) -> Void

  private nonisolated struct Held {
    let request: UInt64
    let work: Work
  }

  private nonisolated enum Readiness {
    case activating(held: [Held])
    case active
    case invalidated(RadioError)
  }

  nonisolated let queue = DispatchSerialQueue(label: "racing.deadbear.wartui.bluetooth")
  nonisolated var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }

  let session: any AccessorySession
  let ids: AccessoryIds
  let scenes: any SceneActivity
  let log: any AppLog
  var picking: Picking?

  private var sink: (any RadioProtocol)?
  private var readiness = Readiness.activating(held: [])

  /// Activates the session at once: iOS lists the devices set up only once it has.
  init(
    session: any AccessorySession, ids: AccessoryIds, scenes: any SceneActivity, log: any AppLog
  ) {
    self.session = session
    self.ids = ids
    self.scenes = scenes
    self.log = log
    session.activate(on: queue) { [weak self] event in
      self?.assumeIsolated { $0.handle(event) }
    }
  }

  // MARK: Requests

  /// Gives the driver where its answers go. Call it before the first request.
  ///
  /// The driver keeps `sink`, which keeps the driver: both live as long as the app does.
  nonisolated func attach(_ sink: any RadioProtocol) {
    queue.async { self.assumeIsolated { $0.sink = sink } }
  }

  /// Runs `work` for `request` once the session is active, in the order requests came, and answers
  /// `RadioErrorKind.noAdapter` in its place when there is no session to run it over.
  ///
  /// The launch's own connect comes before the session is active, so it waits here.
  nonisolated func start(_ request: UInt64, _ work: @escaping Work) {
    queue.async { self.assumeIsolated { $0.admit(Held(request: request, work: work)) } }
  }

  func answer(_ request: UInt64, _ outcome: Completion) {
    sink?.completed(request: request, outcome: outcome)
  }

  private func admit(_ next: Held) {
    switch readiness {
    case .activating(let held): readiness = .activating(held: held + [next])
    case .active: next.work(self)
    case .invalidated(let error): answer(next.request, .failed(error: error))
    }
  }

  /// Moves on from activating, and admits what was held.
  private func become(_ next: Readiness) {
    guard case .activating(let held) = readiness else {
      readiness = next
      return
    }
    readiness = next
    for request in held { admit(request) }
  }

  // MARK: The session's events

  private func handle(_ event: AccessoryEvent) {
    switch event {
    case .activated: become(.active)
    case .invalidated(let error):
      become(
        .invalidated(.failure(.noAdapter, step: "activating the accessory session", error)))
    case .discovered(let device): offer(device)
    case .added(let accessory): keep(accessory)
    case .removed(let accessory): ids.remove(accessory.identifier)
    case .setupFailed(let error):
      log.warn(.failure(step: "setting a device up in the picker", error))
    case .pickerDismissed: finishPicking(.picked(device: picking?.added))
    }
  }
}

nonisolated extension RadioError {
  /// A failure of `step`, for the core's log. It names the error by its kind, and never its text.
  static func failure(_ kind: RadioErrorKind, step: String, _ error: (any Error)?) -> RadioError {
    RadioError(kind: kind, text: .failure(step: step, error))
  }
}

nonisolated extension String {
  /// A log's line for a failure of `step`.
  static func failure(step: String, _ error: (any Error)?) -> String {
    "\(step) failed" + (error.map { ": \($0.logKind)" } ?? "")
  }
}
