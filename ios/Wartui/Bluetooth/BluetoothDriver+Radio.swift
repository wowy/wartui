import CoreBluetooth
import Foundation
import Synchronization
import WartuiCore

/// The link's radio over CoreBluetooth.
///
/// It keeps to `crates/wartui-ffi/README.md` § "What a phone's adapter keeps to":
///
/// - **A request is answered once, whatever becomes of its link.** Each one waits in one place, a
///   scan or a link, and leaves it as it is answered. A link's end answers all it holds.
/// - **It reports for the current link only.** A peer has at most one link in `RadioState.links`. One
///   closed, abandoned or replaced leaves it at once, and its events, which name it by `LinkID`,
///   find nothing there.
/// - **A drop is reported before a later connect is looked at**, since one queue runs both.
/// - **A device not set up is refused before the central is made.** iOS lists what the picker set up,
///   and only the picker pairs.
///
/// It retries nothing. The link driver in `wartui-bridge` times each call, and closes or abandons
/// what it gives up on.
extension BluetoothDriver: RadioDriver {
  /// How long iOS says Bluetooth is off before it is believed. At launch iOS says so for a few
  /// milliseconds before it says Bluetooth is on (`docs/ios-bluetooth-findings.md`).
  static let offAfter = Duration.seconds(1)
  /// How long a closing link has to turn Up's notifications off.
  static let unsubscribeWithin = Duration.milliseconds(500)

  private static let minimumMtu: UInt16 = 23
  /// What a write's ATT header takes of the MTU.
  private static let attHeader = 3

  // MARK: The binding's calls

  nonisolated func pairsOnConnect() -> Bool { false }

  nonisolated func recall(request: UInt64, key: String) {
    start(request) { driver in
      let isSetUp = driver.accessory(at: key) != nil
      driver.answer(request, isSetUp ? .recalled(known: true) : .failed(error: .notSetUp))
    }
  }

  /// Leaves out an accessory whose octets are not kept. iOS may still list one it has just said was
  /// forgotten, and the binding would fill in the octets it remembers.
  nonisolated func known(request: UInt64) {
    start(request) { driver in
      let devices = driver.session.accessories.compactMap { accessory in
        driver.ids.octets(for: accessory.identifier).map {
          Heard(
            peer: accessory.identifier.uuidString, id: $0, name: accessory.label, live: false)
        }
      }
      driver.answer(request, .known(bridges: devices))
    }
  }

  /// iOS's scan hears only the devices set up, so with none it is not started.
  nonisolated func startScan(request: UInt64) {
    start(request) { driver in
      guard !driver.session.accessories.isEmpty else { return driver.answer(request, .done) }
      driver.radio.waitingScans.append(request)
      driver.useCentral()
    }
  }

  nonisolated func stopScan() {
    start { $0.endScan() }
  }

  nonisolated func connect(request: UInt64, peer: String, mayPair: Bool) {
    start(request) { driver in
      guard let accessory = driver.accessory(at: peer) else {
        return driver.answer(request, .failed(error: .notSetUp))
      }
      driver.open(accessory.identifier, for: request)
    }
  }

  /// The library gave up on the connect, so no `close` follows, even when the link came up as it did.
  nonisolated func abandon(peer: String) {
    start { $0.release(peer, unsubscribe: false, why: "the connect was abandoned") }
  }

  nonisolated func discover(request: UInt64, peer: String) {
    ask(.discovery, request, of: peer) { $0.discoverService($1) }
  }

  nonisolated func subscribe(request: UInt64, peer: String) {
    ask(.subscription, request, of: peer) { $0.setNotifying(true, $1) }
  }

  nonisolated func write(request: UInt64, peer: String, bytes: Data, withResponse: Bool) {
    start(request) { driver in
      guard let link = driver.linkUp(to: peer, for: request) else { return }
      let write = Link.Write(request: request, bytes: bytes, withResponse: withResponse)
      driver.radio.links[link.peer]?.unsent.append(write)
      driver.sendWrites(link)
    }
  }

  nonisolated func close(peer: String, unsubscribe: Bool) {
    start { $0.release(peer, unsubscribe: unsubscribe, why: "the link was closed") }
  }

  nonisolated func mtu(peer: String) -> UInt16 {
    linksUp.withLock { $0[peer] } ?? Self.minimumMtu
  }

  nonisolated func isConnected(peer: String) -> Bool {
    linksUp.withLock { $0[peer] != nil }
  }

  // MARK: The central

  /// Makes the central on first need, and goes on with what waits for it.
  private func useCentral() {
    if radio.central == nil {
      radio.central = makeCentral(queue) { [weak self] event in
        self?.assumeIsolated { $0.handle(event) }
      }
    }
    proceed()
  }

  /// Goes on with the scans and the connects that wait, once iOS's Bluetooth can be used, or fails
  /// them once it cannot.
  private func proceed() {
    switch radio.power {
    case .waiting: return
    case .on:
      startWaitingScans()
      for link in radio.links.values where link.isWaiting { connect(link) }
    case .unusable(let error):
      failWaitingScans(with: error)
      for link in radio.links.values where link.isWaiting { end(link, with: error) }
    }
  }

  private func handle(_ event: CentralEvent) {
    switch event {
    case .stateChanged(let state): change(to: state)
    case .heard(let advertisement): hear(advertisement)
    case .connected(let id): rise(id)
    case .ended(let id, let error): ended(id, error)
    case .servicesDiscovered(let id, let hasLinkService, let error):
      if error == nil, hasLinkService, isCurrent(id) {
        radio.central?.discoverCharacteristics(id)
      } else {
        finishDiscovery(id, found: [], error)
      }
    case .characteristicsDiscovered(let id, let found, let error):
      finishDiscovery(id, found: found, error)
    case .notifyingChanged(let id, let isOn, let error):
      // A link let go of answers here for its notifications turned off.
      disconnectUnsubscribed(id)
      finish(.subscription, id, isDone: isOn && error == nil, error)
    case .received(let id, let bytes):
      if isCurrent(id) { sink?.notified(peer: id.peer.uuidString, bytes: bytes) }
    case .written(let id, let error): finish(.write, id, isDone: error == nil, error)
    case .readyToWrite(let id): if isCurrent(id) { sendWrites(id) }
    }
  }

  private func change(to state: CBManagerState) {
    radio.turningOff?.cancel()
    radio.turningOff = nil
    switch state {
    case .poweredOn: radio.power = .on
    case .poweredOff:
      radio.power = .waiting
      radio.turningOff = Task { await believeOff() }
    case .unsupported:
      radio.power = .unusable(
        RadioError(kind: .noAdapter, text: "iOS says Bluetooth is unsupported"))
    case .unauthorized:
      radio.power = .unusable(
        RadioError(kind: .unauthorized, text: "iOS says Bluetooth is unauthorized"))
    case .unknown, .resetting: radio.power = .waiting
    @unknown default: radio.power = .waiting
    }
    if state != .poweredOn { loseLinks() }
    proceed()
  }

  private func believeOff() async {
    try? await clock.sleep(for: Self.offAfter)
    guard !Task.isCancelled else { return }
    radio.power = .unusable(RadioError(kind: .poweredOff, text: "iOS says Bluetooth is off"))
    proceed()
  }

  /// Ends the scan and every link iOS had. It says of neither that it ended: Bluetooth not being on
  /// implies it (`centralManagerDidUpdateState`).
  private func loseLinks() {
    radio.isScanning = false
    for leaving in radio.leaving.values { leaving.unsubscribing?.cancel() }
    radio.leaving = [:]
    let error = RadioError(kind: .disconnected, text: "Bluetooth stopped under the link")
    for link in radio.links.values where !link.isWaiting { end(link, with: error) }
  }

  // MARK: The scan

  private func startWaitingScans() {
    guard !radio.waitingScans.isEmpty else { return }
    let requests = radio.waitingScans
    radio.waitingScans = []
    radio.isScanning = true
    radio.central?.startScan()
    for request in requests { answer(request, .done) }
  }

  private func failWaitingScans(with error: RadioError) {
    let requests = radio.waitingScans
    radio.waitingScans = []
    for request in requests { answer(request, .failed(error: error)) }
  }

  private func endScan() {
    failWaitingScans(with: RadioError(kind: .other, text: "the scan was stopped before it started"))
    guard radio.isScanning else { return }
    radio.isScanning = false
    radio.central?.stopScan()
  }

  private func hear(_ advertisement: Advertisement) {
    guard radio.isScanning,
      let octets = advertisement.serviceData[linkUuids().id.uuidString]
    else { return }
    sink?.heard(
      device: Heard(
        peer: advertisement.peer.uuidString, id: octets, name: advertisement.name, live: true))
  }

  // MARK: A link's life

  private func accessory(at peer: String) -> Accessory? {
    guard let identifier = UUID(uuidString: peer) else { return nil }
    return session.accessories.first { $0.identifier == identifier }
  }

  private func isCurrent(_ id: LinkID) -> Bool { radio.links[id.peer]?.id == id }

  private func open(_ peer: UUID, for request: UInt64) {
    release(peer.uuidString, unsubscribe: false, why: "a later connect replaced the link")
    radio.ends[peer] = nil
    radio.lastSerial += 1
    let id = LinkID(peer: peer, serial: radio.lastSerial)
    radio.links[peer] = Link(id: id, phase: .waiting(request: request))
    useCentral()
  }

  /// Hands a link that waits to iOS, unless the peer's last one has still to end.
  private func connect(_ link: Link) {
    let peer = link.id.peer
    guard case .waiting(let request) = link.phase, let central = radio.central else { return }
    guard let state = central.retrieve(peer) else {
      return end(link, with: RadioError(kind: .other, text: "iOS knows no such peripheral"))
    }
    if let last = radio.leaving[peer] {
      guard state == .disconnected else { return }
      forget(last)
    }
    radio.links[peer]?.phase = .connecting(request: request, made: state != .connected)
    central.connect(link.id)
  }

  private func rise(_ id: LinkID) {
    guard isCurrent(id), case .connecting(let request, let made) = radio.links[id.peer]?.phase
    else { return }
    radio.links[id.peer]?.phase = .up
    noteMtu(id)
    answer(request, .connected(made: made))
  }

  /// iOS says when it has agreed an MTU by no event, so it is read again at each answer that comes
  /// before the library asks for it.
  private func noteMtu(_ id: LinkID) {
    guard let length = radio.central?.maximumWriteLength(id) else { return }
    let mtu = max(UInt16(clamping: length + Self.attHeader), Self.minimumMtu)
    linksUp.withLock { $0[id.peer.uuidString] = mtu }
  }

  /// iOS says the link ended.
  private func ended(_ id: LinkID, _ error: (any Error)?) {
    if let last = radio.leaving[id.peer], last.id == id {
      forget(last)
      proceed()
    } else if isCurrent(id), let link = radio.links[id.peer] {
      end(link, with: link.isUp ? drop(of: link, error) : connectFailure(error))
    }
  }

  private func connectFailure(_ error: (any Error)?) -> RadioError {
    .failure(RadioErrorKind(end: error), step: "connecting", error)
  }

  /// Why a link that was up ended.
  ///
  /// iOS names no bond the peer lost. It shows as a link that drops with `CBError.unknown` before
  /// discovery answers. Once may be anything, so only the second in a row is taken for one. Range is
  /// `connectionTimeout` and the device's own end `peripheralDisconnected`. Neither counts, and
  /// either starts the count again (`docs/ios-bluetooth-findings.md` § "Failures").
  private func drop(of link: Link, _ error: (any Error)?) -> RadioError {
    var kind = RadioErrorKind(end: error)
    if !link.hasDiscovered, (error as? CBError)?.code == .unknown {
      let inARow = radio.bondDrops[link.id.peer, default: 0] + 1
      radio.bondDrops[link.id.peer] = inARow
      if inARow > 1 { kind = .peerForgotBond }
    } else {
      forgetBondDrops(of: link.id.peer)
    }
    return .failure(kind, step: "holding the link", error)
  }

  /// Starts the count of drops that look like a lost bond again: the peer answered on its bond, has
  /// a new one, or its link dropped for another reason.
  func forgetBondDrops(of peer: UUID) { radio.bondDrops[peer] = nil }

  /// Takes a link out, answers what waits on it, and reports the drop of one that was up.
  private func end(_ link: Link, with error: RadioError) {
    remove(link, failing: error)
    radio.ends[link.id.peer] = error
    if link.isUp { sink?.dropped(peer: link.id.peer.uuidString, error: error) }
  }

  private func remove(_ link: Link, failing error: RadioError) {
    radio.links[link.id.peer] = nil
    linksUp.withLock { $0[link.id.peer.uuidString] = nil }
    for request in link.unanswered { answer(request, .failed(error: error)) }
  }

  /// Lets go of the current link to `peer`. It is not a drop, so none is reported.
  private func release(_ peer: String, unsubscribe: Bool, why: String) {
    guard let peer = UUID(uuidString: peer), let link = radio.links[peer] else { return }
    remove(link, failing: RadioError(kind: .disconnected, text: why))
    guard !link.isWaiting else { return }
    if unsubscribe, link.isUp {
      radio.central?.setNotifying(false, link.id)
      let unsubscribing = Task { await disconnectInTime(link.id) }
      radio.leaving[peer] = Leaving(id: link.id, unsubscribing: unsubscribing)
    } else {
      radio.leaving[peer] = Leaving(id: link.id)
      radio.central?.disconnect(link.id)
    }
  }

  private func disconnectInTime(_ id: LinkID) async {
    try? await clock.sleep(for: Self.unsubscribeWithin)
    guard !Task.isCancelled else { return }
    disconnectUnsubscribed(id)
  }

  /// Disconnects a link let go of that waited for its notifications to be off.
  private func disconnectUnsubscribed(_ id: LinkID) {
    guard let last = radio.leaving[id.peer], last.id == id, let waiting = last.unsubscribing
    else { return }
    waiting.cancel()
    radio.leaving[id.peer]?.unsubscribing = nil
    radio.central?.disconnect(id)
  }

  private func forget(_ last: Leaving) {
    last.unsubscribing?.cancel()
    radio.leaving[last.id.peer] = nil
  }

  // MARK: A link's requests

  /// Hands `request` to iOS as `step`, on the link to `peer`.
  private nonisolated func ask(
    _ step: Link.Step, _ request: UInt64, of peer: String,
    _ call: @escaping @Sendable (any Central, LinkID) -> Void
  ) {
    start(request) { driver in
      guard let link = driver.linkUp(to: peer, for: request), let central = driver.radio.central
      else { return }
      driver.radio.links[link.peer]?.asked.append((step, request))
      call(central, link)
    }
  }

  /// The link to `peer`, or nil with `request` failed for why there is none: the library's next
  /// request races the drop here, and has to say what the drop said.
  private func linkUp(to peer: String, for request: UInt64) -> LinkID? {
    let identifier = UUID(uuidString: peer)
    if let link = identifier.flatMap({ radio.links[$0] }), link.isUp { return link.id }
    let end = identifier.flatMap { radio.ends[$0] }
    let error = end ?? RadioError(kind: .disconnected, text: "no link to the device is up")
    answer(request, .failed(error: error))
    return nil
  }

  /// Takes the oldest request for `step` on the link `id`. Nil when the link is not the current one.
  private func take(_ step: Link.Step, _ id: LinkID) -> UInt64? {
    guard isCurrent(id),
      let index = radio.links[id.peer]?.asked.firstIndex(where: { $0.step == step })
    else { return nil }
    return radio.links[id.peer]?.asked.remove(at: index).request
  }

  private func finish(_ step: Link.Step, _ id: LinkID, isDone: Bool, _ error: (any Error)?) {
    guard let request = take(step, id) else { return }
    if isDone {
      noteMtu(id)
      answer(request, .done)
    } else {
      answer(
        request, .failed(error: .failure(RadioErrorKind(step, error), step: step.name, error)))
    }
  }

  private func finishDiscovery(
    _ id: LinkID, found: Set<LinkCharacteristic>, _ error: (any Error)?
  ) {
    guard isCurrent(id) else { return }
    if error == nil {
      radio.links[id.peer]?.hasDiscovered = true
      forgetBondDrops(of: id.peer)
    }
    if error == nil, found != [.up, .down] {
      guard let request = take(.discovery, id) else { return }
      let missing = RadioError(kind: .noService, text: "the link service is missing or incomplete")
      answer(request, .failed(error: missing))
    } else {
      finish(.discovery, id, isDone: error == nil, error)
    }
  }

  /// Hands over the writes that wait, in order, as far as iOS takes them.
  private func sendWrites(_ id: LinkID) {
    guard let central = radio.central else { return }
    while let next = radio.links[id.peer]?.unsent.first,
      next.withResponse || central.canSendWithoutResponse(id)
    {
      radio.links[id.peer]?.unsent.removeFirst()
      central.write(next.bytes, withResponse: next.withResponse, id)
      if next.withResponse {
        radio.links[id.peer]?.asked.append((.write, next.request))
      } else {
        answer(next.request, .done)
      }
    }
  }
}

nonisolated extension RadioError {
  /// The answer for a device the picker has not set up, or that was forgotten in Settings.
  fileprivate static var notSetUp: RadioError {
    RadioError(kind: .noBond, text: "the device is not set up on this phone")
  }
}
