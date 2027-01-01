// A Release build has no sample model and no SIMULATE.
#if DEBUG
  import Foundation
  import Testing
  import WartuiCore

  @testable import Wartui

  @MainActor
  struct DeviceActionTests {
    private func device(_ change: (inout DeviceModel) -> Void = { _ in }) -> DeviceModel {
      var device = SampleModel.noDevice.device
      change(&device)
      return device
    }

    private func title(of action: DeviceAction, in device: DeviceModel) -> String {
      String(localized: action.title(in: device))
    }

    @Test(arguments: [
      (Stage.noBridge, [DeviceAction.findDevices, .simulate]), (.connecting, [.cancel]),
      (.idle, [.disconnect]), (.updating, [.disconnect]), (.waitingForFix, [.disconnect]),
      (.scanning, [.disconnect]), (.stopping, [.disconnect]), (.summary, [.disconnect]),
    ])
    func `device actions shown follow the stage`(stage: Stage, actions: [DeviceAction]) {
      #expect(DeviceAction.shown(in: DevicePhase(stage)) == actions)
    }

    @Test(arguments: [
      (DeviceAction.findDevices, DeviceIntent.findBridges), (.simulate, .simulate(nodes: 14)),
      (.cancel, .disconnect), (.disconnect, .disconnect),
    ])
    func `device action sends its intent to the core`(
      action: DeviceAction, intent: DeviceIntent
    ) {
      let core = FakeAppCore(SampleModel.noDevice)

      AppStore(core: core).send(.device(action.intent))

      #expect(core.sent == [.device(intent)])
    }

    @Test func `FIND DEVICES takes a tap when nothing is being searched for`() {
      #expect(!DeviceAction.findDevices.isLocked(in: device()))
      #expect(title(of: .findDevices, in: device()) == "FIND DEVICES")
    }

    @Test func `FIND DEVICES is locked when a search runs`() {
      let searching = device { $0.connect.searching = true }

      #expect(DeviceAction.findDevices.isLocked(in: searching))
      #expect(title(of: .findDevices, in: searching) == "FIND DEVICES")
    }

    @Test func `FIND DEVICES is locked and counts down when a search has to wait`() {
      let waiting = device { $0.connect.retryInS = 12 }

      #expect(DeviceAction.findDevices.isLocked(in: waiting))
      #expect(title(of: .findDevices, in: waiting) == "FIND DEVICES IN 12 S")
    }

    @Test(arguments: [DeviceAction.simulate, .cancel, .disconnect])
    func `other device actions take a tap when a search runs or has to wait`(
      action: DeviceAction
    ) {
      #expect(
        !action.isLocked(
          in: device {
            $0.connect.searching = true
            $0.connect.retryInS = 12
          }))
    }

    @Test func `FIND DEVICES is the green button when no TRY AGAIN shows`() {
      let retryless = device {
        $0.connect.problem = SampleModel.problem.device.connect.problem
        $0.connect.problem?.bridge = nil
      }

      #expect(DeviceAction.findDevices.isGreen(in: device()))
      #expect(DeviceAction.findDevices.isGreen(in: retryless))
    }

    @Test func `FIND DEVICES is not the green button when TRY AGAIN shows`() {
      #expect(!DeviceAction.findDevices.isGreen(in: SampleModel.problem.device))
    }

    @Test(arguments: [DeviceAction.simulate, .cancel, .disconnect])
    func `other device actions are never the green button`(action: DeviceAction) {
      #expect(!action.isGreen(in: device()))
      #expect(!action.isGreen(in: SampleModel.problem.device))
    }

    @Test func `find hint stands by FIND DEVICES alone`() {
      let hint = TextLine(text: "power-cycle it", tone: .hint)
      let hinted = device { $0.connect.findHint = hint }

      #expect(DeviceAction.findDevices.hint(in: hinted) == hint)
      #expect(DeviceAction.simulate.hint(in: hinted) == nil)
      #expect(DeviceAction.findDevices.hint(in: device { $0.connect.findHint = nil }) == nil)
    }

    @Test func `DISCONNECT asks the core's question when it has one`() {
      let question = TextLine(text: "stop the capture and disconnect?", tone: .warning)
      let capturing = device { $0.disconnectConfirm = question }

      #expect(DeviceAction.disconnect.question(in: capturing) == question)
      #expect(DeviceAction.cancel.question(in: capturing) == nil)
      #expect(DeviceAction.disconnect.question(in: device()) == nil)
    }
  }

  struct ProblemRetryTests {
    private func problem(_ remedy: Remedy, naming bridge: String? = "44:C0") -> Problem {
      Problem(
        line: TextLine(text: "the link closed", tone: .fault), detail: [], remedy: remedy,
        bridge: bridge, over: .bluetooth)
    }

    @Test(arguments: [
      Remedy.retry, .turnBluetoothOn, .grantBluetooth, .powerCycleBridge, .forgetInSystemSettings,
      .grantLocation, .turnLocationOn,
    ])
    func `problem offers a connect to its device when trying again helps`(remedy: Remedy) {
      #expect(problem(remedy).retry == .connect(bridge: "44:C0"))
    }

    @Test(arguments: [Remedy.wait, .acceptPairing, .updateBridge, .updateApp])
    func `problem offers no connect when trying again does not help`(remedy: Remedy) {
      #expect(problem(remedy).retry == nil)
    }

    @Test func `problem offers no connect when it names no device`() {
      #expect(problem(.retry, naming: nil).retry == nil)
    }
  }

  @MainActor
  struct DeviceNoticeTests {
    private let lost = Notice(
      id: 1, line: TextLine(text: "this iPhone forgot the device", tone: .fault))

    @Test func `device tab leaves out a notice its problem repeats`() {
      var device = SampleModel.problem.device
      device.connect.problem?.line = lost.line

      #expect(device.shown(lost) == nil)
    }

    @Test func `device tab shows a notice that says something else`() {
      #expect(SampleModel.problem.device.shown(lost) == lost)
      #expect(SampleModel.noDevice.device.shown(lost) == lost)
    }
  }

  struct NearbyBridgeTests {
    @Test func `nearby device connects by its key`() {
      let nearby = NearbyBridge(name: "wartui 96:C4", key: "96:C4", remembered: false)

      #expect(nearby.connect == .connect(bridge: "96:C4"))
    }
  }

  @MainActor
  struct NodeTileTests {
    private func labels(of device: DeviceModel) -> [String?] {
      device.places.map(\.node?.label)
    }

    @Test func `places hold every node in its own slot when the carrier is full`() {
      let device = SampleModel.idle.device

      #expect(device.places.map(\.id) == Array(0..<14))
      #expect(labels(of: device) == (1...14).map { "N\($0)" })
    }

    @Test func `place is empty where a slot has no node`() {
      var device = SampleModel.idle.device
      device.nodes.remove(at: 3)
      device.nodes.reverse()

      #expect(
        labels(of: device) == ["N1", "N2", "N3", nil] + (5...14).map { "N\($0)" })
    }

    @Test func `places are one for each node, in the core's order, when there is no carrier`() {
      var device = SampleModel.idle.device
      device.slots = 0
      device.nodes = [device.nodes[5], device.nodes[2]]

      #expect(labels(of: device) == ["N6", "N3"])
      #expect(device.places.map(\.id) == [0, 1])
      #expect(SampleModel.noDevice.device.places.isEmpty)
    }

    @Test func `node reads as its label and its status to VoiceOver`() {
      let nodes = SampleModel.connected.device.nodes

      #expect(nodes[2...3].map(\.spoken) == ["N3, alive", "N4, stale"])
    }

    @Test(arguments: [
      (Tone.text, false), (.hint, false), (.ok, false), (.warning, true), (.fault, true),
    ])
    func `node is marked when its status is a warning or a fault`(tone: Tone, isMarked: Bool) {
      var node = SampleModel.idle.device.nodes[0]
      node.status.tone = tone

      #expect(node.isMarked == isMarked)
    }
  }

  @MainActor
  struct NodeChoiceTests {
    private let nodes = SampleModel.connected.device.nodes
    private let n4 = NodeChoice(slot: 3)

    @Test func `node choice holds when its node stays`() {
      var choice = n4
      var changed = nodes
      changed[3].status.text = "alive"
      changed.remove(at: 0)

      choice.keep(among: changed, hasDevice: true)

      #expect(choice == n4)
      #expect(choice.node(among: changed)?.status.text == "alive")
    }

    @Test func `node choice clears when its node goes, and stays clear when the node is back`() {
      var choice = n4

      choice.keep(among: nodes.filter { $0.label != "N4" }, hasDevice: true)
      #expect(choice == NodeChoice())

      choice.keep(among: nodes, hasDevice: true)
      #expect(choice.node(among: nodes) == nil)
    }

    @Test func `node choice holds while the device has no nodes, as when a capture starts`() {
      var choice = n4

      choice.keep(among: [], hasDevice: true)

      #expect(choice == n4)
      #expect(choice.node(among: nodes)?.label == "N4")
    }

    @Test func `node choice clears when the device goes`() {
      var choice = n4

      choice.keep(among: [], hasDevice: false)

      #expect(choice == NodeChoice())
    }

    @Test func `node choice finds its node by the slot and not by the tile`() {
      var moved = nodes
      moved[0].slot = 3
      moved[3].slot = 0

      #expect(n4.node(among: moved)?.label == "N1")
    }
  }

  @MainActor
  struct NodeRowsTests {
    private let stale = SampleModel.connected.device.nodes[3]

    private func words(_ node: NodeCard) -> [String] {
      ValueRow.rows(of: node).map { "\($0.label): \($0.value)" }
    }

    @Test func `node's rows leave out the temperature and the supply when the core gives none`() {
      var node = stale
      node.temperature = nil
      node.supply = nil

      #expect(
        words(node) == [
          "status: stale", "address: 57:84", "firmware: v0.14.2", "scans: 1-11,36-48",
          "sightings: \(48_912.formatted())", "batches lost: 0",
        ])
    }

    @Test func `node's rows hold the temperature and the supply when the core gives them`() {
      var node = stale
      node.supply = TextLine(text: "supply dropped", tone: .warning)

      #expect(
        words(node) == [
          "status: stale", "address: 57:84", "firmware: v0.14.2", "scans: 1-11,36-48",
          "temperature: 52 °C", "supply: supply dropped",
          "sightings: \(48_912.formatted())", "batches lost: 0",
        ])
    }

    @Test func `node's rows wear the tones the core gives`() {
      var node = stale
      node.firmware.tone = .warning
      node.temperature = TextLine(text: "71 °C, hot", tone: .fault)

      let tones = ValueRow.rows(of: node).map(\.tone)

      #expect(tones == [.warning, .text, .warning, .text, .fault, .text, .text])
    }
  }

  struct SkyWatchTests {
    /// A watch on the tab in front of the operator, with a receiver that talks.
    private func watch(isOpen: Bool) -> SkyWatch {
      var watch = SkyWatch(isOpen: isOpen)
      watch.isScreenShown = true
      return watch
    }

    @Test func `sky is asked for when the satellites open and let go when they close`() {
      var watch = watch(isOpen: false)
      #expect(watch.report(isTabInFront: true, hasReceiver: true, isForeground: true) == nil)

      watch.isOpen = true
      #expect(
        watch.report(isTabInFront: true, hasReceiver: true, isForeground: true) == .showSky(true))

      watch.isOpen = false
      #expect(
        watch.report(isTabInFront: true, hasReceiver: true, isForeground: true) == .showSky(false))
    }

    @Test func `sky is let go when the tab is left and asked for again on the way back`() {
      var watch = watch(isOpen: true)
      #expect(
        watch.report(isTabInFront: true, hasReceiver: true, isForeground: true) == .showSky(true))

      watch.isScreenShown = false
      #expect(
        watch.report(isTabInFront: true, hasReceiver: true, isForeground: true) == .showSky(false))

      watch.isScreenShown = true
      #expect(
        watch.report(isTabInFront: true, hasReceiver: true, isForeground: true) == .showSky(true))
    }

    /// iOS makes the connected screen while its tab is away, and says that it appeared.
    @Test func `sky waits for the tab when the device connects behind another`() {
      var watch = watch(isOpen: true)

      let told = [false, true, false].map {
        watch.report(isTabInFront: $0, hasReceiver: true, isForeground: true)
      }

      #expect(told == [nil, .showSky(true), .showSky(false)])
    }

    @Test func `sky is let go when the receiver goes and asked for again when it is back`() {
      var watch = watch(isOpen: true)

      let told = [true, false, true].map {
        watch.report(isTabInFront: true, hasReceiver: $0, isForeground: true)
      }

      #expect(told == [.showSky(true), .showSky(false), .showSky(true)])
    }

    @Test func `sky is let go when the app leaves the foreground and asked for again after`() {
      var watch = watch(isOpen: true)

      let told = [true, false, true].map {
        watch.report(isTabInFront: true, hasReceiver: true, isForeground: $0)
      }

      #expect(told == [.showSky(true), .showSky(false), .showSky(true)])
    }

    @Test func `core is told nothing twice in a row`() {
      var watch = watch(isOpen: true)
      let states = [(true, true), (true, true), (false, true), (false, false), (true, false)]

      let told = states.map {
        watch.report(isTabInFront: true, hasReceiver: $0.0, isForeground: $0.1)
      }

      #expect(told == [.showSky(true), nil, .showSky(false), nil, nil])
    }

    @Test func `closed satellites ask for nothing when the tab comes and goes`() {
      var watch = watch(isOpen: false)
      #expect(watch.report(isTabInFront: true, hasReceiver: true, isForeground: true) == nil)

      watch.isScreenShown = false
      #expect(watch.report(isTabInFront: true, hasReceiver: false, isForeground: false) == nil)
    }
  }
#endif
