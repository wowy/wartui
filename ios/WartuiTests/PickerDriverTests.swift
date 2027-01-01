import AccessorySetupKit
import Foundation
import Synchronization
import Testing
import WartuiCore

@testable import Wartui

/// The driver's picker, over a session, scenes and a radio the test drives.
///
/// A wait on a fake ends with the call it waits for, so a time limit is what fails one that never
/// comes.
@Suite(.timeLimit(.minutes(1)))
final class PickerDriverTests {
  private let session = FakeAccessorySession()
  private let scenes = FakeScenes()
  private let radio = RecordingRadio()
  private let log = RecordingLog()
  private let clock = TestClock()
  private let suite = "test.\(UUID().uuidString)"
  private let ids: AccessoryIds
  private let driver: BluetoothDriver

  private let identifier = UUID()
  private let octets = Data([0x44, 0xC0])

  init() {
    ids = AccessoryIds(suite: suite)
    driver = BluetoothDriver(session: session, ids: ids, scenes: scenes, log: log, clock: clock)
    driver.attach(radio)
  }

  deinit {
    UserDefaults(suiteName: suite)?.removePersistentDomain(forName: suite)
  }

  /// A device as the open picker reports it, with `id` under the id's UUID.
  private func discovered(_ id: Data?) -> AccessoryEvent {
    let key = String(format: "%04X", linkUuids().id)
    return .discovered(DiscoveredDevice(serviceData: id.map { [key: $0] } ?? [:], handle: 0))
  }

  private func added(_ label: String) -> AccessoryEvent {
    .added(Accessory(identifier: identifier, label: label))
  }

  /// Opens the picker for request 1, over an active session.
  private func openPicker() async {
    session.send(.activated)
    driver.pick(request: 1, again: nil)
    _ = await session.nextCall()
  }

  /// Sets up `octets` as an accessory of an active session.
  private func setUpDevice() {
    ids.save(octets, for: identifier)
    session.accessories = [Accessory(identifier: identifier, label: "wartui 44:C0")]
    session.send(.activated)
  }

  // MARK: The session

  @Test func `picker driver holds a pick until the session is activated`() async {
    driver.pick(request: 1, again: nil)
    await driver.settle()
    #expect(session.calls.isEmpty)

    session.send(.activated)

    #expect(await session.nextCall() == .showed(pairingId: pairingUuid()))
  }

  @Test func `driver runs held requests in order when the session is activated`() async {
    for request: UInt64 in 1...3 {
      driver.start(request) { $0.answer(request, .done) }
    }
    await driver.settle()
    #expect(radio.answers.isEmpty)

    session.send(.activated)
    await driver.settle()

    #expect(radio.answers.map(\.request) == [1, 2, 3])
  }

  @Test func `picker driver fails held and later picks when the session is invalidated`() async {
    driver.pick(request: 1, again: nil)
    session.send(.invalidated(ASError(.activationFailed)))
    driver.pick(request: 2, again: nil)
    await driver.settle()

    let error = RadioError(
      kind: .noAdapter, text: "activating the accessory session failed: ASErrorDomain 100")
    #expect(
      radio.answers == [
        .init(request: 1, outcome: .failed(error: error)),
        .init(request: 2, outcome: .failed(error: error)),
      ])
    #expect(session.calls.isEmpty)
  }

  // MARK: The devices offered

  @Test func `picker driver matches the pairing UUID when it shows the picker`() async {
    session.send(.activated)

    driver.pick(request: 1, again: nil)

    #expect(await session.nextCall() == .showed(pairingId: pairingUuid()))
  }

  @Test func `picker driver offers every device found so far, one a label`() async {
    await openPicker()

    session.send(discovered(octets))
    session.send(discovered(Data([0x96, 0xC4])))
    session.send(discovered(octets))
    await driver.settle()

    #expect(
      session.calls.dropFirst() == [
        .updated(labels: ["wartui 44:C0"]),
        .updated(labels: ["wartui 44:C0", "wartui 96:C4"]),
        .updated(labels: ["wartui 44:C0", "wartui 96:C4"]),
      ])
  }

  @Test(arguments: [nil, Data([0x44]), Data([0x44, 0xC0, 0x01])])
  func `picker driver offers nothing and logs it when a device lists no octets`(id: Data?) async {
    await openPicker()

    session.send(discovered(id))
    await driver.settle()

    #expect(session.calls == [.showed(pairingId: pairingUuid())])
    #expect(log.lines == ["the picker left out a device that lists no octets"])
  }

  // MARK: The answer

  @Test func `picker driver keeps the octets under the identifier when a device is added`() async {
    await openPicker()
    session.send(discovered(Data([0x96, 0xC4])))
    session.send(discovered(octets))

    session.send(added("wartui 44:C0"))
    await driver.settle()

    #expect(ids.octets(for: identifier) == octets)
  }

  @Test func `picker driver answers the device added once the picker is dismissed`() async {
    await openPicker()
    session.send(discovered(octets))
    session.send(added("wartui 44:C0"))
    await driver.settle()
    #expect(radio.answers.isEmpty)

    session.send(.pickerDismissed)
    await driver.settle()

    let device = Heard(
      peer: identifier.uuidString, id: octets, name: "wartui 44:C0", live: true)
    #expect(radio.answers == [.init(request: 1, outcome: .picked(device: device))])
  }

  @Test func `picker driver logs a device set up when it matches no label offered`() async {
    await openPicker()
    session.send(discovered(octets))

    session.send(added("wartui 96:C4"))
    await driver.settle()

    #expect(ids.octets(for: identifier) == nil)
    #expect(log.lines == ["a device set up in the picker matches no label offered"])
  }

  @Test func `picker driver answers no device when picker is canceled`() async {
    await openPicker()
    session.send(discovered(octets))

    session.send(.pickerDismissed)
    await driver.settle()

    #expect(radio.answers == [.init(request: 1, outcome: .picked(device: nil))])
  }

  @Test func `picker driver answers once when dismissal follows a failed setup`() async {
    await openPicker()
    session.send(discovered(octets))
    session.send(.setupFailed(ASError(.connectionFailed)))
    await driver.settle()
    #expect(radio.answers.isEmpty)
    #expect(log.lines == ["setting a device up in the picker failed: ASErrorDomain 150"])

    session.send(.pickerDismissed)
    await driver.settle()

    #expect(radio.answers == [.init(request: 1, outcome: .picked(device: nil))])
  }

  @Test func `picker driver answers a failure when the picker cannot be shown`() async {
    session.failShowing(with: .pickerRestricted)
    session.send(.activated)

    driver.pick(request: 1, again: nil)

    let error = RadioError(kind: .other, text: "showing the picker failed: ASErrorDomain 550")
    #expect(await radio.nextAnswer() == .init(request: 1, outcome: .failed(error: error)))
  }

  @Test func `picker driver answers no device when showing the picker is canceled`() async {
    session.failShowing(with: .userCancelled)
    session.send(.activated)

    driver.pick(request: 1, again: nil)

    #expect(await radio.nextAnswer() == .init(request: 1, outcome: .picked(device: nil)))
  }

  @Test func `picker driver answers a failure when iOS never shows the picker`() async {
    session.hangShowing()
    session.send(.activated)

    driver.pick(request: 1, again: nil)
    await clock.sleepBegan()
    clock.advance(by: .milliseconds(4_999))
    await driver.settle()
    #expect(radio.answers.isEmpty)
    clock.advance(by: .milliseconds(1))

    let error = RadioError(kind: .other, text: "showing the picker failed: iOS gave no answer")
    #expect(await radio.nextAnswer() == .init(request: 1, outcome: .failed(error: error)))
  }

  @Test func `picker driver takes the next pick when iOS never showed the last one`() async {
    session.hangShowing()
    session.send(.activated)

    for request in UInt64(1)...2 {
      driver.pick(request: request, again: nil)
      await clock.sleepBegan()
      clock.advance(by: .seconds(5))
      #expect(await radio.nextAnswer()?.request == request)
    }
  }

  @Test func `picker driver keeps a pick open when the one it gave up on fails late`() async {
    session.hangShowing()
    session.send(.activated)
    driver.pick(request: 1, again: nil)
    await clock.sleepBegan()
    clock.advance(by: .seconds(5))
    #expect(await radio.nextAnswer()?.request == 1)
    session.stopHanging()
    driver.pick(request: 2, again: nil)
    await clock.sleepBegan()

    let late = await driver.picking?.opening
    session.failHung(with: .unknown)
    await late?.value
    for _ in 0..<50 { await driver.settle() }

    #expect(radio.answers(to: 2).isEmpty)
  }

  @Test func `picker driver gives the operator all the time they want in the open picker`() async {
    session.send(.activated)

    driver.pick(request: 1, again: nil)
    await clock.sleepBegan()
    while clock.sleeping > 0 { await driver.settle() }
    clock.advance(by: .seconds(600))
    await driver.settle()

    #expect(radio.answers.isEmpty)
  }

  // MARK: Picking a device again

  @Test func `picker driver removes the device and waits for a scene when it picks again`() async {
    setUpDevice()

    driver.pick(request: 1, again: "44:C0")
    #expect(await session.nextCall() == .removed(identifier))
    await scenes.waited()
    await driver.settle()
    #expect(session.calls == [.removed(identifier)])
    scenes.activate()

    #expect(await session.nextCall() == .showed(pairingId: pairingUuid()))
    #expect(radio.answers.isEmpty)
  }

  /// The fake scenes never turn active here, so the picker shows only if nothing waits for one.
  @Test func `picker driver shows the picker at once when the device is not set up`() async {
    setUpDevice()

    driver.pick(request: 1, again: "96:C4")

    #expect(await session.nextCall() == .showed(pairingId: pairingUuid()))
  }

  @Test(arguments: [ASError.Code.userCancelled, .userRestricted])
  func `picker driver answers no device when the removal is declined`(code: ASError.Code) async {
    session.failRemoving(with: code)
    setUpDevice()

    driver.pick(request: 1, again: "44:C0")

    #expect(await radio.nextAnswer() == .init(request: 1, outcome: .picked(device: nil)))
    #expect(session.calls == [.removed(identifier)])
  }

  @Test func `picker driver answers a failure when the removal fails`() async {
    session.failRemoving(with: .unknown)
    setUpDevice()

    driver.pick(request: 1, again: "44:C0")

    let error = RadioError(kind: .other, text: "removing the accessory failed: ASErrorDomain 1")
    #expect(await radio.nextAnswer() == .init(request: 1, outcome: .failed(error: error)))
    #expect(session.calls == [.removed(identifier)])
  }

  @Test func `driver drops the octets when their accessory is removed`() async {
    let other = UUID()
    ids.save(Data([0x96, 0xC4]), for: other)
    setUpDevice()

    session.send(.removed(Accessory(identifier: identifier, label: "wartui 44:C0")))
    await driver.settle()

    #expect(ids.octets(for: identifier) == nil)
    #expect(ids.octets(for: other) == Data([0x96, 0xC4]))
  }

  @Test func `driver reports the change once, after the octets go, when a device is forgotten`()
    async
  {
    setUpDevice()
    let left = Mutex<[Data?]>([])
    radio.atChange { [ids, identifier] in
      left.withLock { $0.append(ids.octets(for: identifier)) }
    }

    session.send(.removed(Accessory(identifier: identifier, label: "wartui 44:C0")))
    await driver.settle()

    #expect(radio.reports == [.devicesChanged])
    #expect(left.withLock { $0 } == [nil])
  }
}
