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
#endif
