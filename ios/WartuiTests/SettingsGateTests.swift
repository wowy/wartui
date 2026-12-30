// A Release build has no fake core.
#if DEBUG
  import Foundation
  import Synchronization
  import Testing
  import WartuiCore

  @testable import Wartui

  /// Starts as its script says, one entry a start.
  nonisolated private final class ScriptedLaunch: AppLaunch {
    private struct State {
      var refusals: [SettingsError?]
      var starts = 0
      var resets = 0
    }

    private let state: Mutex<State>
    private let resetError: CocoaError?

    /// A nil refusal is a start that succeeds.
    init(refusals: [SettingsError?], resetError: CocoaError? = nil) {
      state = Mutex(State(refusals: refusals))
      self.resetError = resetError
    }

    var starts: Int { state.withLock { $0.starts } }
    var resets: Int { state.withLock { $0.resets } }

    func start() throws(SettingsError) -> any AppCore {
      let refusal = state.withLock { state in
        state.starts += 1
        return state.refusals.removeFirst()
      }
      if let refusal { throw refusal }
      return FakeAppCore(SampleModel.noDevice)
    }

    func setSettingsAside() throws {
      state.withLock { $0.resets += 1 }
      if let resetError { throw resetError }
    }
  }

  @MainActor
  struct SettingsGateTests {
    private let log = RecordingLog()
    private let refusal = SettingsError.Read(place: "example")

    private func isOpen(_ gate: SettingsGate) -> Bool {
      if case .open = gate.state { true } else { false }
    }

    private func refusal(of gate: SettingsGate) -> SettingsError? {
      if case .refused(let error) = gate.state { error } else { nil }
    }

    @Test func `gate starts one core when it is opened twice`() async {
      let launch = ScriptedLaunch(refusals: [nil])
      let gate = SettingsGate(launch: launch, log: log)

      async let first: Void = gate.open()
      async let second: Void = gate.open()
      _ = await (first, second)

      #expect(isOpen(gate))
      #expect(launch.starts == 1)
    }

    @Test func `gate holds the error when the settings do not open`() async {
      let gate = SettingsGate(launch: ScriptedLaunch(refusals: [refusal]), log: log)

      await gate.open()

      #expect(refusal(of: gate) == refusal)
    }

    @Test func `gate opens when a reset sets the settings aside`() async {
      let launch = ScriptedLaunch(refusals: [refusal, nil])
      let gate = SettingsGate(launch: launch, log: log)
      await gate.open()

      await gate.reset()

      #expect(isOpen(gate))
      #expect(launch.resets == 1)
    }

    @Test func `gate stays refused and says so when a reset fails`() async {
      let launch = ScriptedLaunch(
        refusals: [refusal], resetError: CocoaError(.fileWriteNoPermission))
      let gate = SettingsGate(launch: launch, log: log)
      await gate.open()

      await gate.reset()

      #expect(refusal(of: gate) == refusal)
      #expect(gate.resetFailed)
      #expect(launch.starts == 1)
      #expect(log.lines == ["resetting the settings failed: NSCocoaErrorDomain 513"])
    }

    @Test func `gate resets nothing when the settings opened`() async {
      let launch = ScriptedLaunch(refusals: [nil])
      let gate = SettingsGate(launch: launch, log: log)
      await gate.open()

      await gate.reset()

      #expect(launch.resets == 0)
    }
  }
#endif
