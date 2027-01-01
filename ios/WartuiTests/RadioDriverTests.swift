import CoreBluetooth
import Foundation
import Testing
import WartuiCore

@testable import Wartui

/// What the driver's radio suites share: a driver over a session, a central, a clock and a radio the
/// test drives.
///
/// `settle` returns once the driver has done what came before it, so nothing here sleeps.
nonisolated final class RadioBench {
  let session = FakeAccessorySession()
  let central = FakeCentral()
  let clock = TestClock()
  let radio = RecordingRadio()
  let ids: AccessoryIds
  let driver: BluetoothDriver
  let device = UUID()
  private let suite = "test.\(UUID().uuidString)"

  var peer: String { device.uuidString }

  init() {
    ids = AccessoryIds(suite: suite)
    driver = BluetoothDriver(
      session: session, ids: ids, scenes: FakeScenes(), log: RecordingLog(), clock: clock,
      makeCentral: { [central] in central.make(on: $0, handler: $1) })
    driver.attach(radio)
    ids.save(Data([0x44, 0xC0]), for: device)
    session.accessories = [Accessory(identifier: device, label: "wartui 44:C0")]
    central.set(.disconnected, of: device)
  }

  deinit {
    UserDefaults(suiteName: suite)?.removePersistentDomain(forName: suite)
  }

  /// Activates the session and connects to the device as `request`, with Bluetooth on.
  func connecting(request: UInt64 = 1) async throws -> LinkID {
    session.send(.activated)
    let before = central.links.count
    driver.connect(request: request, peer: peer, mayPair: true)
    await driver.settle()
    central.send(.stateChanged(.poweredOn))
    await driver.settle()
    try #require(central.links.count == before + 1)
    return try #require(central.links.last)
  }

  /// A link that is up, its connect answered as `request`.
  func connected(request: UInt64 = 1) async throws -> LinkID {
    let link = try await connecting(request: request)
    central.send(.connected(link))
    await driver.settle()
    return link
  }

  /// A link whose service is found, as request 2.
  func discovered() async throws -> LinkID {
    let link = try await connected()
    driver.discover(request: 2, peer: peer)
    central.send(.servicesDiscovered(link, hasLinkService: true, nil))
    central.send(.characteristicsDiscovered(link, [.up, .down], nil))
    await driver.settle()
    return link
  }

  /// A link subscribed to Up, as request 3.
  func subscribed() async throws -> LinkID {
    let link = try await discovered()
    driver.subscribe(request: 3, peer: peer)
    central.send(.notifyingChanged(link, isOn: true, nil))
    await driver.settle()
    return link
  }

  /// Drops `link` with `code`, and returns the kind the drop was reported as.
  func drop(_ link: LinkID, _ code: CBError.Code) async -> RadioErrorKind? {
    central.send(.ended(link, CBError(code)))
    await driver.settle()
    guard case .dropped(_, let error) = radio.reports.last else { return nil }
    return error.kind
  }
}

/// A failure as the driver reports it.
nonisolated func failed(_ kind: RadioErrorKind, _ text: String) -> Completion {
  .failed(error: RadioError(kind: kind, text: text))
}

/// The radio before a link is up: the devices set up, the central's making and state, the scan and
/// the connect.
@Suite(.timeLimit(.minutes(1)))
struct RadioDriverTests {
  private let bench = RadioBench()
  private var driver: BluetoothDriver { bench.driver }
  private var central: FakeCentral { bench.central }
  private var radio: RecordingRadio { bench.radio }
  private var peer: String { bench.peer }

  private let notSetUp = failed(.noBond, "the device is not set up on this phone")

  private func heard(_ serviceData: [String: Data], name: String? = nil) -> CentralEvent {
    .heard(Advertisement(peer: bench.device, name: name, serviceData: serviceData))
  }

  /// Has Bluetooth on and a scan running, as request 1.
  private func scan() async {
    bench.session.send(.activated)
    driver.startScan(request: 1)
    await driver.settle()
    central.send(.stateChanged(.poweredOn))
    await driver.settle()
  }

  // MARK: Requests and the session

  /// Every request the binding makes, and every call with no answer.
  private func callEverything() {
    driver.recall(request: 1, key: peer)
    driver.known(request: 2)
    driver.startScan(request: 3)
    driver.stopScan()
    driver.connect(request: 4, peer: peer, mayPair: true)
    driver.discover(request: 5, peer: peer)
    driver.subscribe(request: 6, peer: peer)
    driver.write(request: 7, peer: peer, bytes: Data([1]), withResponse: true)
    driver.write(request: 8, peer: peer, bytes: Data([1]), withResponse: false)
    driver.abandon(peer: peer)
    driver.close(peer: peer, unsubscribe: true)
  }

  @Test func `radio driver does nothing when the session is not active yet`() async {
    callEverything()
    await driver.settle()

    #expect(radio.reports.isEmpty)
    #expect(central.made == 0)
  }

  @Test func `radio driver answers each held request once when the session is activated`() async {
    callEverything()
    bench.session.send(.activated)
    await driver.settle()

    #expect(radio.answers.map(\.request).sorted() == Array(1...8))
  }

  @Test func `radio driver fails every request when the session is invalidated`() async {
    callEverything()
    bench.session.send(.invalidated(nil))
    await driver.settle()

    let error = failed(.noAdapter, "activating the accessory session failed")
    #expect(radio.answers == (1...8).map { .init(request: $0, outcome: error) })
    #expect(central.made == 0)
  }

  @Test func `radio driver keeps a scan's stop behind its start when both were held`() async {
    driver.startScan(request: 1)
    driver.stopScan()
    driver.startScan(request: 2)
    bench.session.send(.activated)
    await driver.settle()
    central.send(.stateChanged(.poweredOn))
    await driver.settle()

    #expect(radio.answers(to: 1) == [failed(.other, "the scan was stopped before it started")])
    #expect(radio.answers(to: 2) == [.done])
    #expect(central.calls == [.startedScan])
  }

  @Test func `radio driver says it does not pair when asked`() {
    #expect(!driver.pairsOnConnect())
  }

  // MARK: The devices set up

  @Test func `radio driver recalls a device when it is set up`() async {
    bench.session.send(.activated)

    driver.recall(request: 1, key: peer)
    await driver.settle()

    #expect(radio.answers(to: 1) == [.recalled(known: true)])
    #expect(central.made == 0)
  }

  @Test(arguments: [UUID().uuidString, "44:C0"])
  func `radio driver fails a recall as no bond when the device is not set up`(key: String) async {
    bench.session.send(.activated)

    driver.recall(request: 1, key: key)
    await driver.settle()

    #expect(radio.answers(to: 1) == [notSetUp])
    #expect(central.made == 0)
  }

  @Test(arguments: [true, false])
  func `radio driver fails a connect as no bond when the device is not set up`(
    mayPair: Bool
  ) async {
    bench.session.send(.activated)

    driver.connect(request: 1, peer: UUID().uuidString, mayPair: mayPair)
    await driver.settle()

    #expect(radio.answers(to: 1) == [notSetUp])
    #expect(central.made == 0)
  }

  @Test func `radio driver lists the devices set up with their octets when asked`() async {
    let other = UUID()
    bench.ids.save(Data([0x96, 0xC4]), for: other)
    bench.session.accessories.append(Accessory(identifier: other, label: "wartui 96:C4"))
    bench.session.send(.activated)

    driver.known(request: 1)
    await driver.settle()

    let devices = [
      Heard(peer: peer, id: Data([0x44, 0xC0]), name: "wartui 44:C0", live: false),
      Heard(peer: other.uuidString, id: Data([0x96, 0xC4]), name: "wartui 96:C4", live: false),
    ]
    #expect(radio.answers(to: 1) == [.known(bridges: devices)])
    #expect(central.made == 0)
  }

  /// iOS may still have a device in the session as it says that the operator forgot it.
  @Test func `radio driver leaves out a device when it was forgotten and the session still has it`()
    async
  {
    let (other, octets) = (UUID(), Data([0x96, 0xC4]))
    let forgotten = bench.session.accessories[0]
    bench.ids.save(octets, for: other)
    bench.session.accessories.append(Accessory(identifier: other, label: "wartui 96:C4"))
    bench.session.send(.activated)

    bench.session.send(.removed(forgotten))
    driver.known(request: 1)
    await driver.settle()

    let left = Heard(peer: other.uuidString, id: octets, name: "wartui 96:C4", live: false)
    #expect(bench.session.accessories.contains(forgotten))
    #expect(radio.answers(to: 1) == [.known(bridges: [left])])
  }

  // MARK: The central

  @Test func `radio driver makes one central when several requests need it`() async throws {
    await scan()
    _ = try await bench.connected(request: 2)

    #expect(central.made == 1)
  }

  @Test func `radio driver answers a scan and makes no central when no device is set up`() async {
    bench.session.accessories = []
    bench.session.send(.activated)

    driver.startScan(request: 1)
    driver.stopScan()
    await driver.settle()

    #expect(radio.reports == [.completed(1, .done)])
    #expect(central.made == 0)
  }

  @Test(arguments: [CBManagerState.unknown, .resetting])
  func `radio driver waits when iOS has not settled its state`(state: CBManagerState) async {
    bench.session.send(.activated)
    driver.startScan(request: 1)
    driver.connect(request: 2, peer: peer, mayPair: false)
    await driver.settle()
    central.send(.stateChanged(state))
    await driver.settle()
    #expect(radio.reports.isEmpty)
    #expect(central.calls.isEmpty)

    central.send(.stateChanged(.poweredOn))
    await driver.settle()

    #expect(radio.answers(to: 1) == [.done])
    #expect(central.calls.count == 2)
    #expect(central.links.count == 1)
  }

  @Test(arguments: [
    (CBManagerState.unsupported, failed(.noAdapter, "iOS says Bluetooth is unsupported")),
    (.unauthorized, failed(.unauthorized, "iOS says Bluetooth is unauthorized")),
  ])
  func `radio driver fails waiting and later requests when Bluetooth is unusable`(
    state: CBManagerState, error: Completion
  ) async {
    bench.session.send(.activated)
    driver.startScan(request: 1)
    driver.connect(request: 2, peer: peer, mayPair: true)
    await driver.settle()

    central.send(.stateChanged(state))
    await driver.settle()
    driver.startScan(request: 3)
    driver.connect(request: 4, peer: peer, mayPair: true)
    await driver.settle()

    #expect(radio.reports == (1...4).map { .completed($0, error) })
    #expect(central.calls.isEmpty)
  }

  @Test func `radio driver fails as powered off when Bluetooth stays off for a second`() async {
    bench.session.send(.activated)
    driver.connect(request: 1, peer: peer, mayPair: true)
    await driver.settle()
    central.send(.stateChanged(.poweredOff))
    await bench.clock.sleepBegan()

    bench.clock.advance(by: .milliseconds(999))
    await driver.settle()
    #expect(radio.reports.isEmpty)
    bench.clock.advance(by: .milliseconds(1))

    let error = failed(.poweredOff, "iOS says Bluetooth is off")
    #expect(await radio.nextAnswer() == .init(request: 1, outcome: error))
    driver.startScan(request: 2)
    #expect(await radio.nextAnswer() == .init(request: 2, outcome: error))
  }

  @Test func `radio driver connects when Bluetooth reads off for a moment at launch`() async {
    bench.session.send(.activated)
    driver.connect(request: 1, peer: peer, mayPair: true)
    await driver.settle()
    central.send(.stateChanged(.poweredOff))
    await bench.clock.sleepBegan()

    central.send(.stateChanged(.poweredOn))
    await driver.settle()

    #expect(bench.clock.sleeping == 0)
    #expect(radio.reports.isEmpty)
    #expect(central.links.count == 1)
  }

  // MARK: The scan

  @Test func `radio driver answers a scan when it starts`() async {
    await scan()

    #expect(central.calls == [.startedScan])
    #expect(radio.reports == [.completed(1, .done)])
  }

  @Test func `radio driver reports only devices with the id when it scans`() async {
    await scan()
    let id = Data([0x44, 0xC0])

    central.send(heard(["180F": Data([0x57])]))
    central.send(heard(["5754": id], name: "wartui 44:C0"))
    central.send(heard(["5754": id]))
    await driver.settle()

    #expect(
      radio.reports.dropFirst() == [
        .heard(Heard(peer: peer, id: id, name: "wartui 44:C0", live: true)),
        .heard(Heard(peer: peer, id: id, name: nil, live: true)),
      ])
  }

  @Test func `radio driver reports nothing when the scan was stopped`() async {
    await scan()

    driver.stopScan()
    central.send(heard(["5754": Data([0x44, 0xC0])]))
    await driver.settle()

    #expect(central.calls == [.startedScan, .stoppedScan])
    #expect(radio.reports == [.completed(1, .done)])
  }

  // MARK: The connect

  @Test(arguments: [(CBPeripheralState.disconnected, true), (.connected, false)])
  func `radio driver says whether it made the link when it connects`(
    state: CBPeripheralState, made: Bool
  ) async throws {
    central.set(state, of: bench.device)
    let link = try await bench.connecting()
    #expect(radio.reports.isEmpty)

    central.send(.connected(link))
    await driver.settle()

    #expect(link.peer == bench.device)
    #expect(radio.reports == [.completed(1, .connected(made: made))])
  }

  @Test func `radio driver fails a connect when iOS knows no such peripheral`() async {
    central.set(nil, of: bench.device)
    bench.session.send(.activated)
    driver.connect(request: 1, peer: peer, mayPair: true)
    await driver.settle()

    central.send(.stateChanged(.poweredOn))
    await driver.settle()

    #expect(radio.reports == [.completed(1, failed(.other, "iOS knows no such peripheral"))])
  }

  @Test(arguments: [
    (CBError.Code.connectionFailed, RadioErrorKind.disconnected),
    (.peerRemovedPairingInformation, .peerForgotBond),
  ])
  func `radio driver fails a connect and reports no drop when the link never comes up`(
    code: CBError.Code, kind: RadioErrorKind
  ) async throws {
    let link = try await bench.connecting()

    central.send(.ended(link, CBError(code)))
    await driver.settle()

    let error = failed(kind, "connecting failed: CBErrorDomain \(code.rawValue)")
    #expect(radio.reports == [.completed(1, error)])
  }

  @Test func `radio driver cancels and fails a connect when it is abandoned`() async throws {
    let link = try await bench.connecting()

    driver.abandon(peer: peer)
    central.send(.connected(link))
    central.send(.ended(link, nil))
    await driver.settle()

    #expect(central.calls.last == .disconnected(link))
    #expect(radio.reports == [.completed(1, failed(.disconnected, "the connect was abandoned"))])
    #expect(!driver.isConnected(peer: peer))
  }

  @Test func `radio driver never connects when abandoned before Bluetooth is on`() async {
    bench.session.send(.activated)
    driver.connect(request: 1, peer: peer, mayPair: true)
    driver.abandon(peer: peer)
    await driver.settle()

    central.send(.stateChanged(.poweredOn))
    await driver.settle()

    #expect(radio.reports == [.completed(1, failed(.disconnected, "the connect was abandoned"))])
    #expect(central.calls.isEmpty)
  }

  @Test func `radio driver disconnects when abandoned as the link came up`() async throws {
    let link = try await bench.connected()

    driver.abandon(peer: peer)
    await driver.settle()

    #expect(central.calls.last == .disconnected(link))
    #expect(!driver.isConnected(peer: peer))
  }

  #if targetEnvironment(simulator)
    /// A simulator's central is unsupported, so this shows only that the live one reports its state
    /// to the driver, on the driver's queue.
    @Test func `radio driver answers no adapter over the system's central in a simulator`() async {
      let driver = BluetoothDriver(
        session: bench.session, ids: bench.ids, scenes: FakeScenes(), log: RecordingLog())
      driver.attach(radio)
      bench.session.send(.activated)

      driver.startScan(request: 1)

      let error = failed(.noAdapter, "iOS says Bluetooth is unsupported")
      #expect(await radio.nextAnswer() == .init(request: 1, outcome: error))
    }
  #endif
}
