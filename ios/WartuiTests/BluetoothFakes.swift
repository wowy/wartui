import AccessorySetupKit
import CoreBluetooth
import Dispatch
import Foundation
import Synchronization
import WartuiCore

@testable import Wartui

/// An accessory session a test drives: it keeps what the driver asks of it, and hands the driver an
/// event as iOS does, on the driver's own queue.
nonisolated final class FakeAccessorySession: AccessorySession {
  enum Call: Equatable {
    case showed(pairingId: UInt16)
    case updated(labels: [String])
    case removed(UUID)
  }

  private struct State {
    var accessories: [Accessory] = []
    var showFailure: ASError?
    var showHangs = false
    var hung: AsyncThrowingStream<Void, any Error>.Continuation?
    var removeFailure: ASError?
    var calls: [Call] = []
    var deliver: (@Sendable (AccessoryEvent) -> Void)?
  }

  private let state = Mutex(State())
  private let made = AsyncStream.makeStream(of: Call.self)

  /// Every call so far.
  var calls: [Call] { state.withLock { $0.calls } }

  /// Whether the driver has activated it.
  var isActivated: Bool { state.withLock { $0.deliver != nil } }

  var accessories: [Accessory] {
    get { state.withLock { $0.accessories } }
    set { state.withLock { $0.accessories = newValue } }
  }

  func failShowing(with code: ASError.Code) {
    state.withLock { $0.showFailure = ASError(code) }
  }

  /// Has showing the picker give no answer, until `failHung`, or its task is canceled.
  func hangShowing() {
    state.withLock { $0.showHangs = true }
  }

  /// Has the next show of the picker answer, and leaves the last one hanging.
  func stopHanging() {
    state.withLock { $0.showHangs = false }
  }

  /// Ends the last hung show of the picker with a failure.
  func failHung(with code: ASError.Code) {
    state.withLock { $0.hung }?.finish(throwing: ASError(code))
  }

  func failRemoving(with code: ASError.Code) {
    state.withLock { $0.removeFailure = ASError(code) }
  }

  /// The next call this has not given yet, once there is one.
  func nextCall() async -> Call? {
    for await call in made.stream { return call }
    return nil
  }

  func send(_ event: AccessoryEvent) {
    state.withLock { $0.deliver }?(event)
  }

  func activate(
    on queue: DispatchSerialQueue, handler: @escaping @Sendable (AccessoryEvent) -> Void
  ) {
    state.withLock { $0.deliver = { event in queue.async { handler(event) } } }
  }

  func showPicker(pairingId: UInt16) async throws {
    record(.showed(pairingId: pairingId))
    if state.withLock({ $0.showHangs }) {
      let hang = AsyncThrowingStream.makeStream(of: Void.self, throwing: (any Error).self)
      state.withLock { $0.hung = hang.continuation }
      for try await _ in hang.stream {}
    }
    if let failure = state.withLock({ $0.showFailure }) { throw failure }
  }

  func updatePicker(
    showing items: [PickerItem], completion: @escaping @Sendable ((any Error)?) -> Void
  ) {
    record(.updated(labels: items.map(\.label)))
    completion(nil)
  }

  func remove(_ identifier: UUID) async throws {
    record(.removed(identifier))
    if let failure = state.withLock({ $0.removeFailure }) { throw failure }
  }

  private func record(_ call: Call) {
    state.withLock { $0.calls.append(call) }
    made.continuation.yield(call)
  }
}

/// Scenes that are active only once a test says so.
nonisolated final class FakeScenes: SceneActivity {
  private let waits = AsyncStream.makeStream(of: Void.self)
  private let activations = AsyncStream.makeStream(of: Void.self)

  /// Returns once the driver waits for a scene.
  func waited() async {
    for await _ in waits.stream { return }
  }

  func activate() { activations.continuation.yield() }

  func waitUntilActive() async {
    waits.continuation.yield()
    for await _ in activations.stream { return }
  }
}

/// The binding's radio, keeping what the driver tells it.
nonisolated final class RecordingRadio: RadioProtocol {
  struct Answer: Equatable {
    let request: UInt64
    let outcome: Completion
  }

  enum Report: Equatable {
    case completed(UInt64, Completion)
    case heard(Heard)
    case notified(peer: String, Data)
    case dropped(peer: String, RadioError)
    case devicesChanged
  }

  private let kept = Mutex<[Report]>([])
  private let atChange = Mutex<(@Sendable () -> Void)?>(nil)
  private let given = AsyncStream.makeStream(of: Answer.self)

  /// Everything told so far, in order.
  var reports: [Report] { kept.withLock { $0 } }

  /// Every answer so far.
  var answers: [Answer] {
    reports.compactMap { report in
      guard case .completed(let request, let outcome) = report else { return nil }
      return Answer(request: request, outcome: outcome)
    }
  }

  /// The answers `request` has had.
  func answers(to request: UInt64) -> [Completion] {
    answers.filter { $0.request == request }.map(\.outcome)
  }

  /// The next answer this has not given yet, once there is one.
  func nextAnswer() async -> Answer? {
    for await answer in given.stream { return answer }
    return nil
  }

  /// Has each change of the devices set up run `look` first, on the driver's queue.
  func atChange(_ look: @escaping @Sendable () -> Void) { atChange.withLock { $0 = look } }

  func completed(request: UInt64, outcome: Completion) {
    keep(.completed(request, outcome))
    given.continuation.yield(Answer(request: request, outcome: outcome))
  }

  func heard(device: Heard) { keep(.heard(device)) }
  func notified(peer: String, bytes: Data) { keep(.notified(peer: peer, bytes)) }
  func dropped(peer: String, error: RadioError) { keep(.dropped(peer: peer, error)) }

  func devicesChanged() {
    atChange.withLock { $0 }?()
    keep(.devicesChanged)
  }

  private func keep(_ report: Report) { kept.withLock { $0.append(report) } }
}

/// A central a test scripts: it keeps what the driver asks of it, and hands the driver an event as
/// the live one does. A peripheral's state follows both, as iOS's does.
nonisolated final class FakeCentral: Central, Sendable {
  enum Call: Equatable {
    case startedScan
    case stoppedScan
    case connected(LinkID)
    case disconnected(LinkID)
    case discoveredService(LinkID)
    case discoveredCharacteristics(LinkID)
    case setNotifying(Bool, LinkID)
    case wrote(Data, withResponse: Bool, LinkID)
  }

  private struct Script {
    var made = 0
    var calls: [Call] = []
    var states: [UUID: CBPeripheralState] = [:]
    var maximumWriteLength = 244
    /// How many more writes without response it takes.
    var room = Int.max
    var deliver: (@Sendable (CentralEvent) -> Void)?
    var atConnect: (@Sendable () -> Void)?
  }

  private let script = Mutex(Script())

  /// How often the driver made its central.
  var made: Int { script.withLock { $0.made } }

  var calls: [Call] { script.withLock { $0.calls } }

  /// The links the driver connected, in order.
  var links: [LinkID] {
    calls.compactMap { call in
      if case .connected(let link) = call { link } else { nil }
    }
  }

  var maximumWriteLength: Int {
    get { script.withLock { $0.maximumWriteLength } }
    set { script.withLock { $0.maximumWriteLength = newValue } }
  }

  var room: Int {
    get { script.withLock { $0.room } }
    set { script.withLock { $0.room = newValue } }
  }

  /// Sets a peripheral's state, or has iOS know none.
  func set(_ state: CBPeripheralState?, of peer: UUID) {
    script.withLock { $0.states[peer] = state }
  }

  /// Has each connect asked of it run `look` first, on the driver's queue.
  func atConnect(_ look: @escaping @Sendable () -> Void) {
    script.withLock { $0.atConnect = look }
  }

  /// This central, as the driver makes it.
  func make(
    on queue: DispatchSerialQueue, handler: @escaping @Sendable (CentralEvent) -> Void
  ) -> any Central {
    script.withLock {
      $0.made += 1
      $0.deliver = { event in queue.async { handler(event) } }
    }
    return self
  }

  func send(_ event: CentralEvent) {
    switch event {
    case .connected(let link): set(.connected, of: link.peer)
    case .ended(let link, _): set(.disconnected, of: link.peer)
    default: break
    }
    script.withLock { $0.deliver }?(event)
  }

  func startScan() { record(.startedScan) }
  func stopScan() { record(.stoppedScan) }
  func retrieve(_ peer: UUID) -> CBPeripheralState? { script.withLock { $0.states[peer] } }

  func connect(_ link: LinkID) {
    script.withLock { $0.atConnect }?()
    record(.connected(link))
    set(.connecting, of: link.peer)
  }

  func disconnect(_ link: LinkID) {
    record(.disconnected(link))
    set(.disconnecting, of: link.peer)
  }

  func discoverService(_ link: LinkID) { record(.discoveredService(link)) }
  func discoverCharacteristics(_ link: LinkID) { record(.discoveredCharacteristics(link)) }
  func setNotifying(_ isOn: Bool, _ link: LinkID) { record(.setNotifying(isOn, link)) }
  func maximumWriteLength(_ link: LinkID) -> Int { maximumWriteLength }
  func canSendWithoutResponse(_ link: LinkID) -> Bool { room > 0 }

  func write(_ bytes: Data, withResponse: Bool, _ link: LinkID) {
    record(.wrote(bytes, withResponse: withResponse, link))
    if !withResponse { script.withLock { $0.room -= 1 } }
  }

  private func record(_ call: Call) { script.withLock { $0.calls.append(call) } }
}

/// A clock that moves only when a test moves it.
nonisolated final class TestClock: Clock {
  struct Instant: InstantProtocol {
    var offset = Duration.zero

    func advanced(by duration: Duration) -> Instant { Instant(offset: offset + duration) }
    func duration(to other: Instant) -> Duration { other.offset - offset }
    static func < (left: Instant, right: Instant) -> Bool { left.offset < right.offset }
  }

  private struct Sleeper {
    let deadline: Instant
    let continuation: CheckedContinuation<Void, any Error>
  }

  private struct State {
    var now = Instant()
    var sleepers: [UUID: Sleeper] = [:]
  }

  private let state = Mutex(State())
  private let begun = AsyncStream.makeStream(of: Void.self)

  var now: Instant { state.withLock { $0.now } }
  var minimumResolution: Duration { .zero }

  /// How many sleeps are neither over nor canceled.
  var sleeping: Int { state.withLock { $0.sleepers.count } }

  /// Returns once a sleep this has not given yet has begun.
  func sleepBegan() async {
    for await _ in begun.stream { return }
  }

  func advance(by duration: Duration) {
    let due = state.withLock { state in
      state.now = state.now.advanced(by: duration)
      let due = state.sleepers.filter { $0.value.deadline <= state.now }
      for id in due.keys { state.sleepers[id] = nil }
      return due.values.map(\.continuation)
    }
    for continuation in due { continuation.resume() }
  }

  func sleep(until deadline: Instant, tolerance: Duration?) async throws {
    let id = UUID()
    try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { continuation in
        let isCanceled = state.withLock { state in
          guard !Task.isCancelled else { return true }
          state.sleepers[id] = Sleeper(deadline: deadline, continuation: continuation)
          return false
        }
        if isCanceled { continuation.resume(throwing: CancellationError()) }
        begun.continuation.yield()
      }
    } onCancel: {
      let sleeper = state.withLock { $0.sleepers.removeValue(forKey: id) }
      sleeper?.continuation.resume(throwing: CancellationError())
    }
  }
}

extension BluetoothDriver {
  /// Returns once the driver has done everything handed to its queue before this.
  func settle() {}
}
