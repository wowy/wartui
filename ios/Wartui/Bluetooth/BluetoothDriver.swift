import Dispatch
import Foundation
import Synchronization
import WartuiCore

/// The phone's Bluetooth for the app core: the accessory picker, which finds and pairs a device
/// (`BluetoothDriver+Picker.swift`), and the radio the link runs on (`BluetoothDriver+Radio.swift`).
///
/// Its executor is the queue iOS calls it back on. So the core's calls and iOS's events run one at a
/// time in the order they came, with no hop between the two. A binding call hops onto the queue and
/// returns at once.
actor BluetoothDriver {
  /// What a request or a call does, once it may.
  typealias Work = @Sendable (isolated BluetoothDriver) -> Void

  private nonisolated struct Held {
    /// What to answer when the work cannot run, or nil for a call that has no answer.
    let request: UInt64?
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
  let clock: any Clock<Duration>
  let makeCentral: MakeCentral
  /// The MTU of each link that is up, by its peer: what the two calls that answer at once read.
  nonisolated let linksUp = Mutex<[String: UInt16]>([:])
  var picking: Picking?
  var radio = RadioState()

  /// Where answers and reports go.
  private(set) var sink: (any RadioProtocol)?
  private var readiness = Readiness.activating(held: [])

  /// Activates the session at once: iOS lists the devices set up only once it has.
  init(
    session: any AccessorySession, ids: AccessoryIds, scenes: any SceneActivity, log: any AppLog,
    clock: any Clock<Duration> = ContinuousClock(),
    makeCentral: @escaping MakeCentral = { SystemCentral(queue: $0, handler: $1) }
  ) {
    self.session = session
    self.ids = ids
    self.scenes = scenes
    self.log = log
    self.clock = clock
    self.makeCentral = makeCentral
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
  /// The launch's own connect comes before the session is active, so it waits here. A call with no
  /// answer gives no request. It waits in the same order, so it never overtakes the request it is
  /// about, and is dropped when there is no session.
  nonisolated func start(_ request: UInt64? = nil, _ work: @escaping Work) {
    queue.async { self.assumeIsolated { $0.admit(Held(request: request, work: work)) } }
  }

  func answer(_ request: UInt64, _ outcome: Completion) {
    sink?.completed(request: request, outcome: outcome)
  }

  private func admit(_ next: Held) {
    switch readiness {
    case .activating(let held): readiness = .activating(held: held + [next])
    case .active: next.work(self)
    case .invalidated(let error):
      if let request = next.request { answer(request, .failed(error: error)) }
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
    case .added(let accessory):
      forgetBondDrops(of: accessory.identifier)
      keep(accessory)
    case .removed(let accessory):
      // First, since the core asks for the devices set up as soon as it is told.
      ids.remove(accessory.identifier)
      sink?.devicesChanged()
    case .setupFailed(let error):
      log.warn(step: "setting a device up in the picker", error: error)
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
