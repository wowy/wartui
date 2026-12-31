import AccessorySetupKit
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
    var removeFailure: ASError?
    var calls: [Call] = []
    var deliver: (@Sendable (AccessoryEvent) -> Void)?
  }

  private let state = Mutex(State())
  private let made = AsyncStream.makeStream(of: Call.self)

  /// Every call so far.
  var calls: [Call] { state.withLock { $0.calls } }

  var accessories: [Accessory] {
    get { state.withLock { $0.accessories } }
    set { state.withLock { $0.accessories = newValue } }
  }

  func failShowing(with code: ASError.Code) {
    state.withLock { $0.showFailure = ASError(code) }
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

/// The binding's radio, keeping the answers the driver gives it.
nonisolated final class RecordingRadio: RadioProtocol {
  struct Answer: Equatable {
    let request: UInt64
    let outcome: Completion
  }

  private let kept = Mutex<[Answer]>([])
  private let given = AsyncStream.makeStream(of: Answer.self)

  /// Every answer so far.
  var answers: [Answer] { kept.withLock { $0 } }

  /// The next answer this has not given yet, once there is one.
  func nextAnswer() async -> Answer? {
    for await answer in given.stream { return answer }
    return nil
  }

  func completed(request: UInt64, outcome: Completion) {
    let answer = Answer(request: request, outcome: outcome)
    kept.withLock { $0.append(answer) }
    given.continuation.yield(answer)
  }

  func heard(device: Heard) {}
  func notified(peer: String, bytes: Data) {}
  func dropped(peer: String, error: RadioError) {}
}

extension BluetoothDriver {
  /// Returns once the driver has done everything handed to its queue before this.
  func settle() {}
}
