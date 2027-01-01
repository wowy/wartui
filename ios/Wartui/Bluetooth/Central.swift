import CoreBluetooth
import Dispatch
import Foundation
import Synchronization
import WartuiCore

/// One link to a peer, from its connect until its end.
///
/// CoreBluetooth has one `CBPeripheral` for a peer, whatever its links, so the peer alone does not
/// tell a callback of this link from one of the link before.
nonisolated struct LinkID: Hashable, Sendable {
  let peer: UUID
  let serial: UInt64
}

/// The link service's characteristics.
nonisolated enum LinkCharacteristic: Sendable {
  case up, down
}

/// What a scan heard of a device.
nonisolated struct Advertisement: Sendable {
  let peer: UUID
  let name: String?
  /// By each UUID as `UInt16.uuidString` spells it.
  let serviceData: [String: Data]
}

/// What the central tells the driver. A link's event names the link it is about.
nonisolated enum CentralEvent: Sendable {
  case stateChanged(CBManagerState)
  case heard(Advertisement)
  case connected(LinkID)
  /// The connect failed, or the link dropped or was disconnected.
  case ended(LinkID, (any Error)?)
  case servicesDiscovered(LinkID, hasLinkService: Bool, (any Error)?)
  case characteristicsDiscovered(LinkID, Set<LinkCharacteristic>, (any Error)?)
  /// Up's notifications are on or off, or could not be changed.
  case notifyingChanged(LinkID, isOn: Bool, (any Error)?)
  case received(LinkID, Data)
  /// The peer answered a write.
  case written(LinkID, (any Error)?)
  case readyToWrite(LinkID)
}

/// iOS's Bluetooth central and its peripherals, behind a protocol so a test drives them: a
/// simulator has none.
///
/// The driver calls it on its own queue, and its events come back there. All but its making waits
/// for `CBManagerState.poweredOn`.
nonisolated protocol Central {
  /// Scans for every device, whatever services it lists.
  func startScan()
  func stopScan()

  /// The state of the peripheral iOS knows as `peer`, or nil when it knows none.
  func retrieve(_ peer: UUID) -> CBPeripheralState?
  /// Connects to a peer retrieved. What iOS says of the peer from now on is about `link`.
  func connect(_ link: LinkID)
  /// Cancels a connect, or disconnects. An `ended` event follows.
  func disconnect(_ link: LinkID)

  func discoverService(_ link: LinkID)
  func discoverCharacteristics(_ link: LinkID)
  func setNotifying(_ isOn: Bool, _ link: LinkID)
  /// The longest write without response.
  func maximumWriteLength(_ link: LinkID) -> Int
  func canSendWithoutResponse(_ link: LinkID) -> Bool
  func write(_ bytes: Data, withResponse: Bool, _ link: LinkID)
}

/// Makes a central whose events go to the handler, on the queue.
typealias MakeCentral =
  @Sendable (DispatchSerialQueue, @escaping @Sendable (CentralEvent) -> Void) -> any Central

/// The central of the system.
///
/// It is not `Sendable`, and lives in the driver's isolation. Its delegate methods touch only its
/// constants and `current`, so they are right on any thread, and each puts its event on the queue
/// itself: a simulator's accessory session calls back on the main queue whatever queue it is given.
nonisolated final class SystemCentral: NSObject, Central {
  private let queue: DispatchSerialQueue
  private let handler: @Sendable (CentralEvent) -> Void
  private let service: CBUUID
  private let up: CBUUID
  private let down: CBUUID
  /// The link each peer's callbacks are about. It is read as a callback comes, before the hop onto
  /// the queue, so one that a new connect overtakes there still names the old link.
  private let current = Mutex<[UUID: LinkID]>([:])
  /// iOS cancels a connect whose peripheral nothing holds.
  private var peripherals: [UUID: CBPeripheral] = [:]
  private lazy var manager = CBCentralManager(delegate: self, queue: queue)

  init(queue: DispatchSerialQueue, handler: @escaping @Sendable (CentralEvent) -> Void) {
    let uuids = linkUuids()
    self.queue = queue
    self.handler = handler
    service = CBUUID(string: uuids.service)
    up = CBUUID(string: uuids.up)
    down = CBUUID(string: uuids.down)
    super.init()
    // Its state comes as an event once it is made.
    _ = manager
  }

  func startScan() { manager.scanForPeripherals(withServices: nil) }

  func stopScan() { manager.stopScan() }

  func retrieve(_ peer: UUID) -> CBPeripheralState? {
    let peripheral = manager.retrievePeripherals(withIdentifiers: [peer]).first
    peripherals[peer] = peripheral
    return peripheral?.state
  }

  func connect(_ link: LinkID) {
    guard let peripheral = peripherals[link.peer] else { return }
    current.withLock { $0[link.peer] = link }
    peripheral.delegate = self
    manager.connect(peripheral)
  }

  func disconnect(_ link: LinkID) {
    guard let peripheral = peripherals[link.peer] else { return }
    manager.cancelPeripheralConnection(peripheral)
  }

  func discoverService(_ link: LinkID) { peripherals[link.peer]?.discoverServices([service]) }

  func discoverCharacteristics(_ link: LinkID) {
    guard let peripheral = peripherals[link.peer], let service = linkService(of: peripheral)
    else { return }
    peripheral.discoverCharacteristics([up, down], for: service)
  }

  func setNotifying(_ isOn: Bool, _ link: LinkID) {
    guard let peripheral = peripherals[link.peer], let up = characteristic(up, of: peripheral)
    else { return }
    peripheral.setNotifyValue(isOn, for: up)
  }

  func maximumWriteLength(_ link: LinkID) -> Int {
    peripherals[link.peer]?.maximumWriteValueLength(for: .withoutResponse) ?? 0
  }

  func canSendWithoutResponse(_ link: LinkID) -> Bool {
    peripherals[link.peer]?.canSendWriteWithoutResponse ?? false
  }

  func write(_ bytes: Data, withResponse: Bool, _ link: LinkID) {
    guard let peripheral = peripherals[link.peer], let down = characteristic(down, of: peripheral)
    else { return }
    peripheral.writeValue(bytes, for: down, type: withResponse ? .withResponse : .withoutResponse)
  }

  private func linkService(of peripheral: CBPeripheral) -> CBService? {
    peripheral.services?.first { $0.uuid == service }
  }

  private func characteristic(_ id: CBUUID, of peripheral: CBPeripheral) -> CBCharacteristic? {
    linkService(of: peripheral)?.characteristics?.first { $0.uuid == id }
  }

  /// Hands the driver the event of `peripheral`'s current link.
  private func send(_ peripheral: CBPeripheral, _ event: (LinkID) -> CentralEvent) {
    guard let link = current.withLock({ $0[peripheral.identifier] }) else { return }
    send(event(link))
  }

  private func send(_ event: CentralEvent) {
    queue.async { [handler] in handler(event) }
  }
}

nonisolated extension SystemCentral: CBCentralManagerDelegate {
  func centralManagerDidUpdateState(_ central: CBCentralManager) {
    send(.stateChanged(central.state))
  }

  func centralManager(
    _ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
    advertisementData: [String: Any], rssi: NSNumber
  ) {
    send(
      .heard(
        Advertisement(
          peer: peripheral.identifier,
          name: advertisementData[CBAdvertisementDataLocalNameKey] as? String,
          serviceData: ServiceData.read(advertisementData))))
  }

  func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
    send(peripheral) { .connected($0) }
  }

  func centralManager(
    _ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: (any Error)?
  ) {
    send(peripheral) { .ended($0, error) }
  }

  func centralManager(
    _ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral,
    error: (any Error)?
  ) {
    send(peripheral) { .ended($0, error) }
  }
}

nonisolated extension SystemCentral: CBPeripheralDelegate {
  func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: (any Error)?) {
    let hasLinkService = linkService(of: peripheral) != nil
    send(peripheral) { .servicesDiscovered($0, hasLinkService: hasLinkService, error) }
  }

  func peripheral(
    _ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService,
    error: (any Error)?
  ) {
    var found: Set<LinkCharacteristic> = []
    if characteristic(up, of: peripheral) != nil { found.insert(.up) }
    if characteristic(down, of: peripheral) != nil { found.insert(.down) }
    send(peripheral) { .characteristicsDiscovered($0, found, error) }
  }

  func peripheral(
    _ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic,
    error: (any Error)?
  ) {
    send(peripheral) { .notifyingChanged($0, isOn: characteristic.isNotifying, error) }
  }

  /// The app reads no value, so each is a notification's. Only Up notifies.
  func peripheral(
    _ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic,
    error: (any Error)?
  ) {
    guard let bytes = characteristic.value else { return }
    send(peripheral) { .received($0, bytes) }
  }

  func peripheral(
    _ peripheral: CBPeripheral, didWriteValueFor characteristic: CBCharacteristic,
    error: (any Error)?
  ) {
    send(peripheral) { .written($0, error) }
  }

  func peripheralIsReady(toSendWriteWithoutResponse peripheral: CBPeripheral) {
    send(peripheral) { .readyToWrite($0) }
  }
}
