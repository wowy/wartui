#if DEBUG
  import Synchronization
  import WartuiCore

  /// An app core of canned models, for the fixtures, the previews and the tests.
  ///
  /// It hands its models over one at a time, where the binding skips to the newest, so a test sees
  /// each. It serves one follower.
  nonisolated final class FakeAppCore: AppCore {
    private struct State {
      var models: [AppModelNumbered]
      var steps: [AppModel]
      var hasEnded = false
      var waiter: CheckedContinuation<AppModelNumbered?, Never>?
      var asked: [UInt64] = []
      var sent: [WartuiIntent] = []

      func next(after seq: UInt64) -> AppModelNumbered? { models.first { $0.seq > seq } }
    }

    private let state: Mutex<State>
    private let refusal: Rejected?

    /// A core on `model`, which refuses every intent with `refusal` when given one. Each Device or
    /// Scan intent it takes shows the next of `steps`, whatever it asks for.
    init(_ model: AppModel, steps: [AppModel] = [], refusing refusal: Rejected? = nil) {
      state = Mutex(State(models: [AppModelNumbered(seq: 1, value: model)], steps: steps))
      self.refusal = refusal
    }

    /// The numbers `nextModel` was asked to go past, in order.
    var asked: [UInt64] { state.withLock { $0.asked } }
    /// The intents taken, in order.
    var sent: [WartuiIntent] { state.withLock { $0.sent } }

    func publish(_ model: AppModel) {
      let (waiter, next) = state.withLock { state in
        let next = AppModelNumbered(seq: UInt64(state.models.count) + 1, value: model)
        state.models.append(next)
        return (state.waiter.take(), next)
      }
      waiter?.resume(returning: next)
    }

    /// Shuts the core down: `nextModel` gives nil past the last model.
    func end() {
      let waiter = state.withLock { state in
        state.hasEnded = true
        return state.waiter.take()
      }
      waiter?.resume(returning: nil)
    }

    func model() -> AppModelNumbered {
      state.withLock { $0.models[$0.models.count - 1] }
    }

    func nextModel(after seq: UInt64) async -> AppModelNumbered? {
      await withTaskCancellationHandler {
        await withCheckedContinuation { continuation in
          // Read under the lock: a cancellation either shows here or finds the waiter below.
          let answer: AppModelNumbered?? = state.withLock { state in
            state.asked.append(seq)
            if let next = state.next(after: seq) { return .some(next) }
            if state.hasEnded || Task.isCancelled { return .some(nil) }
            state.waiter = continuation
            return nil
          }
          if let answer { continuation.resume(returning: answer) }
        }
      } onCancel: {
        state.withLock { $0.waiter.take() }?.resume(returning: nil)
      }
    }

    func send(_ intent: WartuiIntent) throws {
      if let refusal { throw refusal }
      let next: AppModel? = state.withLock { state in
        state.sent.append(intent)
        switch intent {
        case .device, .scan: return state.steps.isEmpty ? nil : state.steps.removeFirst()
        case .map, .captures, .settings: return nil
        }
      }
      if let next { publish(next) }
    }
  }
#endif
