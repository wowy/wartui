// A Release build has no fake core.
#if DEBUG
  import Observation
  import Testing
  import WartuiCore

  @testable import Wartui

  @MainActor
  struct AppStoreTests {
    private let log = RecordingLog()

    private func model(saying line: String) -> AppModel {
      var model = SampleModel.noDevice
      model.link.line.text = line
      return model
    }

    @Test func `store holds the core's model when it is made`() {
      let store = AppStore(core: FakeAppCore(model(saying: "first")), log: log)

      #expect(store.model.link.line.text == "first")
    }

    @Test func `store follows each model in order until the core shuts down`() async {
      let core = FakeAppCore(model(saying: "first"))
      let store = AppStore(core: core, log: log)
      core.publish(model(saying: "second"))
      core.publish(model(saying: "third"))
      core.end()

      await store.follow()

      #expect(store.model.link.line.text == "third")
      #expect(core.asked == [1, 2, 3])
    }

    @Test func `store shows a model published while it waits for one`() async {
      let core = FakeAppCore(model(saying: "first"))
      let store = AppStore(core: core, log: log)
      async let following: Void = store.follow()

      var shown: [String] = []
      for await line in Observations({ store.model.link.line.text }) {
        shown.append(line)
        if line == "first" { core.publish(model(saying: "second")) } else { break }
      }
      core.end()
      await following

      #expect(shown == ["first", "second"])
    }

    @Test func `store stops following when its task is canceled`() async {
      let core = FakeAppCore(model(saying: "first"))
      let store = AppStore(core: core, log: log)

      await withTaskGroup(of: Void.self) { group in
        group.addTask { await store.follow() }
        core.publish(model(saying: "second"))
        for await line in Observations({ store.model.link.line.text }) where line == "second" {
          break
        }
        // The core has not shut down, so the group ends only if the cancellation ends the loop.
        group.cancelAll()
      }

      #expect(store.model.link.line.text == "second")
    }

    @Test func `store asks for no model when its task is already canceled`() async {
      let core = FakeAppCore(model(saying: "first"))
      let store = AppStore(core: core, log: log)

      await withTaskGroup(of: Void.self) { group in
        group.cancelAll()
        group.addTask { await store.follow() }
      }

      #expect(core.asked.isEmpty)
    }

    @Test func `store sends an intent to the core`() {
      let core = FakeAppCore(SampleModel.noDevice)

      AppStore(core: core, log: log).send(.captures(.refresh))

      #expect(core.sent == [.captures(.refresh)])
      #expect(log.lines.isEmpty)
    }

    @Test func `store logs a rejected intent by its tab and never its text`() {
      let core = FakeAppCore(SampleModel.noDevice, refusing: .ShutDown)

      AppStore(core: core, log: log).send(.settings(.addExcluded("example-ssid")))

      #expect(
        log.lines == [
          "sending the core an intent from Settings failed: WartuiCore.Rejected 0"
        ])
    }
  }
#endif
