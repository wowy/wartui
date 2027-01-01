import CoreBluetooth
import Foundation
import Synchronization
import Testing
import WartuiCore

@testable import Wartui

/// The radio's links once they are up: their requests, their ends, and one link beside the next.
@Suite(.timeLimit(.minutes(1)))
struct RadioLinkTests {
  private let bench = RadioBench()
  private var driver: BluetoothDriver { bench.driver }
  private var central: FakeCentral { bench.central }
  private var radio: RecordingRadio { bench.radio }
  private var peer: String { bench.peer }

  private let outOfRange = RadioError(
    kind: .disconnected, text: "holding the link failed: CBErrorDomain 6")

  // MARK: Discovery and the subscription

  @Test func `radio driver answers discovery when it finds the service, Up and Down`()
    async throws
  {
    let link = try await bench.connected()

    driver.discover(request: 2, peer: peer)
    central.send(.servicesDiscovered(link, hasLinkService: true, nil))
    await driver.settle()
    #expect(
      central.calls.suffix(2) == [.discoveredService(link), .discoveredCharacteristics(link)])
    #expect(radio.answers(to: 2).isEmpty)
    central.send(.characteristicsDiscovered(link, [.up, .down], nil))
    await driver.settle()

    #expect(radio.answers(to: 2) == [.done])
  }

  @Test(arguments: [nil, [], [.up], [.down]] as [Set<LinkCharacteristic>?])
  func `radio driver answers no service when any of the three is missing`(
    found: Set<LinkCharacteristic>?
  ) async throws {
    let link = try await bench.connected()

    driver.discover(request: 2, peer: peer)
    central.send(.servicesDiscovered(link, hasLinkService: found != nil, nil))
    if let found { central.send(.characteristicsDiscovered(link, found, nil)) }
    await driver.settle()

    let error = failed(.noService, "the link service is missing or incomplete")
    #expect(radio.answers(to: 2) == [error])
  }

  @Test func `radio driver fails discovery when iOS fails it`() async throws {
    let link = try await bench.connected()

    driver.discover(request: 2, peer: peer)
    central.send(.servicesDiscovered(link, hasLinkService: false, CBATTError(.unlikelyError)))
    await driver.settle()

    let error = failed(.other, "discovering the link service failed: CBATTErrorDomain 14")
    #expect(radio.answers(to: 2) == [error])
  }

  @Test func `radio driver answers a subscription when Up is confirmed notifying`() async throws {
    let link = try await bench.discovered()

    driver.subscribe(request: 3, peer: peer)
    await driver.settle()
    #expect(central.calls.last == .setNotifying(true, link))
    #expect(radio.answers(to: 3).isEmpty)
    central.send(.notifyingChanged(link, isOn: true, nil))
    central.send(.received(link, Data([1, 2])))
    central.send(.received(link, Data([3])))
    await driver.settle()

    #expect(
      radio.reports.suffix(3) == [
        .completed(3, .done), .notified(peer: peer, Data([1, 2])),
        .notified(peer: peer, Data([3])),
      ])
  }

  // MARK: The error map

  /// The refusal of a link the peer holds no bond for, on the two requests that can be refused so.
  /// `CBError` has a 15 too, which is none.
  @Test(arguments: [
    (CBATTError(.insufficientAuthentication) as any Error & Sendable, RadioErrorKind.notBonded),
    (CBATTError(.insufficientEncryption), .notBonded),
    (CBATTError(.unlikelyError), .other),
    (CBError(.encryptionTimedOut), .other),
    (CBError(.peerRemovedPairingInformation), .peerForgotBond),
  ])
  func `radio driver names why a subscription or a write failed when it does`(
    error: any Error & Sendable, kind: RadioErrorKind
  ) async throws {
    let link = try await bench.discovered()

    driver.subscribe(request: 3, peer: peer)
    central.send(.notifyingChanged(link, isOn: false, error))
    driver.write(request: 4, peer: peer, bytes: Data([1]), withResponse: true)
    await driver.settle()
    central.send(.written(link, error))
    await driver.settle()

    #expect(radio.answers(to: 3) == [failed(kind, "subscribing to Up failed: \(error.logKind)")])
    #expect(radio.answers(to: 4) == [failed(kind, "writing to Down failed: \(error.logKind)")])
  }

  /// An error's own text can name the device.
  @Test func `radio driver never holds a peer or an error's text when it fails`() async throws {
    let link = try await bench.discovered()
    let poison = NSError(
      domain: CBErrorDomain, code: 6, userInfo: [NSLocalizedDescriptionKey: "poison \(peer)"])

    driver.subscribe(request: 3, peer: peer)
    central.send(.ended(link, poison))
    await driver.settle()

    #expect(radio.answers(to: 3) == [.failed(error: outOfRange)])
  }

  // MARK: Writes

  @Test func `radio driver answers a write with response when the peer has`() async throws {
    let link = try await bench.discovered()

    driver.write(request: 4, peer: peer, bytes: Data([1]), withResponse: true)
    driver.write(request: 5, peer: peer, bytes: Data([2]), withResponse: true)
    await driver.settle()
    #expect(radio.answers(to: 4).isEmpty)
    central.send(.written(link, nil))
    await driver.settle()
    #expect(radio.answers(to: 4) == [.done])
    #expect(radio.answers(to: 5).isEmpty)
    central.send(.written(link, CBATTError(.unlikelyError)))
    await driver.settle()

    #expect(
      radio.answers(to: 5) == [failed(.other, "writing to Down failed: CBATTErrorDomain 14")])
    #expect(
      central.calls.suffix(2) == [
        .wrote(Data([1]), withResponse: true, link), .wrote(Data([2]), withResponse: true, link),
      ])
  }

  @Test func `radio driver answers a write without response when iOS takes it`() async throws {
    let link = try await bench.discovered()

    driver.write(request: 4, peer: peer, bytes: Data([1]), withResponse: false)
    await driver.settle()

    #expect(central.calls.last == .wrote(Data([1]), withResponse: false, link))
    #expect(radio.answers(to: 4) == [.done])
  }

  @Test func `radio driver keeps writes in order when iOS has no room for one`() async throws {
    let link = try await bench.discovered()
    let before = central.calls.count
    central.room = 1

    for request: UInt64 in 4...6 {
      driver.write(
        request: request, peer: peer, bytes: Data([UInt8(request)]), withResponse: false)
    }
    driver.write(request: 7, peer: peer, bytes: Data([7]), withResponse: true)
    await driver.settle()
    #expect(radio.answers.map(\.request).suffix(1) == [4])
    #expect(central.calls.count == before + 1)

    central.room = 1
    central.send(.readyToWrite(link))
    await driver.settle()
    #expect(radio.answers.map(\.request).suffix(2) == [4, 5])

    central.room = 1
    central.send(.readyToWrite(link))
    await driver.settle()

    #expect(radio.answers.map(\.request).suffix(3) == [4, 5, 6])
    #expect(
      central.calls.dropFirst(before) == [
        .wrote(Data([4]), withResponse: false, link), .wrote(Data([5]), withResponse: false, link),
        .wrote(Data([6]), withResponse: false, link), .wrote(Data([7]), withResponse: true, link),
      ])
  }

  // MARK: The MTU

  @Test func `radio driver reads the smallest MTU when there is no link`() async throws {
    #expect(driver.mtu(peer: peer) == 23)
    #expect(!driver.isConnected(peer: peer))

    let link = try await bench.connected()
    #expect(driver.isConnected(peer: peer))
    _ = await bench.drop(link, .connectionTimeout)

    #expect(driver.mtu(peer: peer) == 23)
    #expect(!driver.isConnected(peer: peer))
  }

  /// iOS agrees the MTU after it says the link is up, and says so by no event.
  @Test func `radio driver reads the MTU agreed when the subscription is answered`() async throws {
    central.maximumWriteLength = 20
    let link = try await bench.discovered()
    #expect(driver.mtu(peer: peer) == 23)

    central.maximumWriteLength = 244
    driver.subscribe(request: 3, peer: peer)
    central.send(.notifyingChanged(link, isOn: true, nil))
    await driver.settle()

    #expect(driver.mtu(peer: peer) == 247)
  }

  // MARK: A drop

  @Test func `radio driver fails waiting requests, then reports the drop, when a link drops`()
    async throws
  {
    let link = try await bench.subscribed()
    let before = radio.reports.count
    central.room = 0
    driver.discover(request: 4, peer: peer)
    driver.subscribe(request: 5, peer: peer)
    driver.write(request: 6, peer: peer, bytes: Data([1]), withResponse: true)
    driver.write(request: 7, peer: peer, bytes: Data([2]), withResponse: false)
    central.send(.received(link, Data([9])))
    central.send(.ended(link, CBError(.connectionTimeout)))
    // Nothing answers or drops twice.
    central.send(.written(link, nil))
    central.send(.ended(link, CBError(.connectionTimeout)))
    await driver.settle()

    #expect(
      radio.reports.dropFirst(before) == [
        .notified(peer: peer, Data([9])),
        .completed(4, .failed(error: outOfRange)), .completed(5, .failed(error: outOfRange)),
        .completed(6, .failed(error: outOfRange)), .completed(7, .failed(error: outOfRange)),
        .dropped(peer: peer, outOfRange),
      ])
  }

  @Test func `radio driver reports the drop before it connects again when a connect follows`()
    async throws
  {
    let link = try await bench.subscribed()
    let before = radio.reports.count
    driver.write(request: 4, peer: peer, bytes: Data([1]), withResponse: true)
    let atConnect = Mutex<[RecordingRadio.Report]>([])
    central.atConnect { [radio] in atConnect.withLock { $0 = radio.reports } }

    central.send(.ended(link, CBError(.connectionTimeout)))
    driver.connect(request: 5, peer: peer, mayPair: false)
    await driver.settle()
    let next = try #require(central.links.last)
    central.send(.connected(next))
    await driver.settle()

    #expect(next != link)
    let drop: [RecordingRadio.Report] = [
      .completed(4, .failed(error: outOfRange)), .dropped(peer: peer, outOfRange),
    ]
    #expect(atConnect.withLock { $0.dropFirst(before) } == drop[...])
    #expect(
      radio.reports.dropFirst(before) == drop + [.completed(5, .connected(made: true))])
  }

  @Test func `radio driver fails a request with the drop's error when it arrives after the drop`()
    async throws
  {
    let link = try await bench.connected()
    _ = await bench.drop(link, .connectionTimeout)

    driver.discover(request: 2, peer: peer)
    driver.write(request: 3, peer: peer, bytes: Data([1]), withResponse: false)
    await driver.settle()

    #expect(radio.answers(to: 2) == [.failed(error: outOfRange)])
    #expect(radio.answers(to: 3) == [.failed(error: outOfRange)])
  }

  @Test func `radio driver forgets why a link dropped when the peer is connected again`()
    async throws
  {
    let link = try await bench.connected()
    _ = await bench.drop(link, .connectionTimeout)

    driver.connect(request: 2, peer: peer, mayPair: false)
    driver.discover(request: 3, peer: peer)
    await driver.settle()

    #expect(radio.answers(to: 3) == [failed(.disconnected, "no link to the device is up")])
  }

  /// iOS need not say that each link ended.
  @Test func `radio driver ends its links when Bluetooth goes off`() async throws {
    let link = try await bench.subscribed()
    let before = radio.reports.count
    driver.write(request: 4, peer: peer, bytes: Data([1]), withResponse: true)

    central.send(.stateChanged(.poweredOff))
    central.send(.ended(link, CBError(.connectionTimeout)))
    await driver.settle()

    let error = RadioError(kind: .disconnected, text: "Bluetooth stopped under the link")
    #expect(
      radio.reports.dropFirst(before) == [
        .completed(4, .failed(error: error)), .dropped(peer: peer, error),
      ])
    #expect(!driver.isConnected(peer: peer))
  }

  // MARK: One link beside the next

  @Test func `radio driver ignores a link's callbacks when a later one replaced it`() async throws {
    let old = try await bench.subscribed()
    driver.close(peer: peer, unsubscribe: false)
    central.send(.ended(old, nil))
    let link = try await bench.connected(request: 4)
    driver.discover(request: 5, peer: peer)
    driver.subscribe(request: 6, peer: peer)
    driver.write(request: 7, peer: peer, bytes: Data([1]), withResponse: true)
    await driver.settle()
    let before = (radio.reports, central.calls)

    central.send(.connected(old))
    central.send(.servicesDiscovered(old, hasLinkService: true, nil))
    central.send(.characteristicsDiscovered(old, [.up, .down], nil))
    central.send(.notifyingChanged(old, isOn: true, nil))
    central.send(.received(old, Data([9])))
    central.send(.written(old, nil))
    central.send(.readyToWrite(old))
    central.send(.ended(old, CBError(.unknown)))
    await driver.settle()

    #expect(link != old)
    #expect(radio.reports == before.0)
    #expect(central.calls == before.1)
    #expect(driver.isConnected(peer: peer))
  }

  @Test func `radio driver connects once the last link has ended when a connect follows a close`()
    async throws
  {
    let old = try await bench.subscribed()
    driver.close(peer: peer, unsubscribe: false)
    driver.connect(request: 4, peer: peer, mayPair: false)
    await driver.settle()
    #expect(central.links == [old])

    central.send(.ended(old, nil))
    await driver.settle()

    #expect(central.links.count == 2)
    #expect(radio.answers(to: 4).isEmpty)
    #expect(!radio.reports.contains { if case .dropped = $0 { true } else { false } })
  }

  /// The peripheral can read `disconnected` while the event for the link's end is still queued, and a
  /// connect goes then. Until that event a canceled connect stays `disconnecting`, so this covers no
  /// event that never comes.
  @Test func `radio driver connects at once when the last link reads disconnected`() async throws {
    _ = try await bench.connecting()
    driver.abandon(peer: peer)
    await driver.settle()
    central.set(.disconnected, of: bench.device)

    driver.connect(request: 2, peer: peer, mayPair: false)
    await driver.settle()

    #expect(central.links.count == 2)
  }

  @Test func `radio driver lets go of the old link when a connect replaces it`() async throws {
    let old = try await bench.connected()
    driver.discover(request: 2, peer: peer)

    driver.connect(request: 3, peer: peer, mayPair: false)
    await driver.settle()
    #expect(central.calls.last == .disconnected(old))
    central.send(.ended(old, nil))
    await driver.settle()

    #expect(
      radio.answers(to: 2) == [failed(.disconnected, "a later connect replaced the link")])
    #expect(central.links.count == 2)
  }

  // MARK: The close

  @Test func `radio driver disconnects at once when closed without unsubscribing`() async throws {
    let link = try await bench.subscribed()
    let before = (radio.reports.count, central.calls.count)
    driver.write(request: 4, peer: peer, bytes: Data([1]), withResponse: true)

    driver.close(peer: peer, unsubscribe: false)
    central.send(.received(link, Data([9])))
    central.send(.ended(link, nil))
    await driver.settle()

    #expect(
      radio.reports.dropFirst(before.0) == [
        .completed(4, failed(.disconnected, "the link was closed"))
      ])
    #expect(
      central.calls.dropFirst(before.1) == [
        .wrote(Data([1]), withResponse: true, link), .disconnected(link),
      ])
    #expect(!driver.isConnected(peer: peer))
  }

  @Test func `radio driver disconnects once Up is off when closed with unsubscribing`()
    async throws
  {
    let link = try await bench.subscribed()
    let before = (radio.reports.count, central.calls.count)

    driver.close(peer: peer, unsubscribe: true)
    await bench.clock.sleepBegan()
    await driver.settle()
    #expect(central.calls.dropFirst(before.1) == [.setNotifying(false, link)])
    central.send(.notifyingChanged(link, isOn: false, nil))
    await driver.settle()

    #expect(central.calls.dropFirst(before.1) == [.setNotifying(false, link), .disconnected(link)])
    #expect(bench.clock.sleeping == 0)
    #expect(radio.reports.count == before.0)
  }

  @Test func `radio driver disconnects after 500 ms when Up is never confirmed off`()
    async throws
  {
    let link = try await bench.subscribed()
    driver.close(peer: peer, unsubscribe: true)
    await bench.clock.sleepBegan()

    bench.clock.advance(by: .milliseconds(499))
    await driver.settle()
    #expect(central.calls.last == .setNotifying(false, link))
    bench.clock.advance(by: .milliseconds(1))
    while central.calls.last != .disconnected(link) { await driver.settle() }

    central.send(.notifyingChanged(link, isOn: false, nil))
    await driver.settle()
    #expect(central.calls.filter { $0 == .disconnected(link) }.count == 1)
  }

  @Test func `radio driver never disconnects when the link drops as it unsubscribes`()
    async throws
  {
    let link = try await bench.subscribed()
    driver.close(peer: peer, unsubscribe: true)
    await bench.clock.sleepBegan()

    central.send(.ended(link, CBError(.connectionTimeout)))
    await driver.settle()

    #expect(bench.clock.sleeping == 0)
    #expect(central.calls.last == .setNotifying(false, link))
    #expect(!radio.reports.contains { if case .dropped = $0 { true } else { false } })
  }

  @Test(arguments: [true, false])
  func `radio driver does nothing when it closes a link that dropped`(
    unsubscribe: Bool
  ) async throws {
    let link = try await bench.subscribed()
    _ = await bench.drop(link, .connectionTimeout)
    let before = (radio.reports, central.calls)

    driver.close(peer: peer, unsubscribe: unsubscribe)
    await driver.settle()

    #expect(radio.reports == before.0)
    #expect(central.calls == before.1)
  }

  // MARK: A bond the peer lost

  /// Drops a new link before discovery answers, and returns the kind reported.
  private func dropEarly(_ code: CBError.Code, asking: Bool = true) async throws -> RadioErrorKind?
  {
    let link = try await bench.connected()
    if asking { driver.discover(request: 2, peer: peer) }
    return await bench.drop(link, code)
  }

  @Test(arguments: [true, false])
  func `radio driver says the peer forgot the bond when a link drops early twice in a row`(
    asking: Bool
  ) async throws {
    #expect(try await dropEarly(.unknown, asking: asking) == .disconnected)
    #expect(try await dropEarly(.unknown, asking: asking) == .peerForgotBond)
    #expect(try await dropEarly(.unknown, asking: asking) == .peerForgotBond)
  }

  @Test func `radio driver fails discovery as the drop when the peer forgot the bond`()
    async throws
  {
    _ = try await dropEarly(.unknown)
    _ = try await dropEarly(.unknown)

    #expect(
      radio.answers(to: 2) == [
        failed(.disconnected, "holding the link failed: CBErrorDomain 0"),
        failed(.peerForgotBond, "holding the link failed: CBErrorDomain 0"),
      ])
  }

  @Test(arguments: [CBError.Code.connectionTimeout, .peripheralDisconnected])
  func `radio driver counts only error 0 in a row when links drop early`(
    code: CBError.Code
  ) async throws {
    #expect(try await dropEarly(code) == .disconnected)
    #expect(try await dropEarly(code) == .disconnected)
    #expect(try await dropEarly(.unknown) == .disconnected)
    #expect(try await dropEarly(code) == .disconnected)
    #expect(try await dropEarly(.unknown) == .disconnected)
    #expect(try await dropEarly(.unknown) == .peerForgotBond)
  }

  @Test func `radio driver says the peer forgot the bond at once when iOS names it`() async throws {
    #expect(try await dropEarly(.peerRemovedPairingInformation) == .peerForgotBond)
  }

  /// A drop after an answered discovery counts for nothing, and the answer ends the count.
  @Test func `radio driver counts early drops afresh when a discovery was answered`() async throws {
    _ = try await dropEarly(.unknown)
    let link = try await bench.discovered()
    #expect(await bench.drop(link, .unknown) == .disconnected)

    #expect(try await dropEarly(.unknown) == .disconnected)
  }

  @Test func `radio driver counts early drops afresh when the device is picked again`()
    async throws
  {
    _ = try await dropEarly(.unknown)

    bench.session.send(.added(Accessory(identifier: bench.device, label: "wartui 44:C0")))

    #expect(try await dropEarly(.unknown) == .disconnected)
  }

  @Test func `radio driver counts early drops of each device when two drop`() async throws {
    let other = UUID()
    central.set(.disconnected, of: other)
    bench.session.accessories.append(Accessory(identifier: other, label: "wartui 96:C4"))
    _ = try await dropEarly(.unknown)

    driver.connect(request: 4, peer: other.uuidString, mayPair: false)
    await driver.settle()
    let link = try #require(central.links.last)
    central.send(.connected(link))

    #expect(link.peer == other)
    #expect(await bench.drop(link, .unknown) == .disconnected)
  }
}
