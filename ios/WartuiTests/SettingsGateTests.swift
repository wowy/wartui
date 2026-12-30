// A Release build has no fake core.
#if DEBUG
  import Synchronization
  import Testing

  @testable import Wartui

  /// Starts a fake core, and counts the starts.
  nonisolated private final class CountingLaunch: AppLaunch {
    private let count = Mutex(0)

    var starts: Int { count.withLock { $0 } }

    func start() -> any AppCore {
      count.withLock { $0 += 1 }
      return FakeAppCore(SampleModel.noDevice)
    }
  }

  @MainActor
  struct SettingsGateTests {
    private func isOpen(_ gate: SettingsGate) -> Bool {
      if case .open = gate.state { true } else { false }
    }

    @Test func `gate opens over the core it starts`() async {
      let gate = SettingsGate(launch: CountingLaunch(), log: RecordingLog())
      #expect(!isOpen(gate))

      await gate.open()

      #expect(isOpen(gate))
    }

    @Test func `gate starts one core when it is opened twice at once`() async {
      let launch = CountingLaunch()
      let gate = SettingsGate(launch: launch, log: RecordingLog())

      async let first: Void = gate.open()
      async let second: Void = gate.open()
      _ = await (first, second)

      #expect(isOpen(gate))
      #expect(launch.starts == 1)
    }

    @Test func `gate starts no other core when it is opened again`() async {
      let launch = CountingLaunch()
      let gate = SettingsGate(launch: launch, log: RecordingLog())
      await gate.open()

      await gate.open()

      #expect(launch.starts == 1)
    }
  }
#endif
