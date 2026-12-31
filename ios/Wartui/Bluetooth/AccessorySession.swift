import AccessorySetupKit
import CoreBluetooth
import SwiftUI
import UIKit

/// A device set up on this phone, as iOS lists it.
nonisolated struct Accessory: Equatable, Sendable {
  /// The identifier CoreBluetooth knows its peripheral by.
  let identifier: UUID
  let label: String
}

/// A device the open picker found. It has no identifier until it is set up.
nonisolated struct DiscoveredDevice: Sendable {
  /// What it advertises as service data, by each UUID as `UInt16.uuidString` spells it.
  let serviceData: [String: Data]
  /// What the session knows it by. Only the session that made it reads it.
  let handle: any Sendable
}

/// An entry in the open picker.
nonisolated struct PickerItem: Sendable {
  let label: String
  let device: DiscoveredDevice
}

/// What the session tells the app. iOS has more events, which the app has no use for.
nonisolated enum AccessoryEvent: Sendable {
  case activated
  case invalidated((any Error)?)
  case discovered(DiscoveredDevice)
  case added(Accessory)
  case removed(Accessory)
  /// The picker stays up, and its dismissal follows.
  case setupFailed((any Error)?)
  case pickerDismissed
}

/// iOS's accessory setup, behind a protocol so a test drives it: a simulator has none.
///
/// It throws iOS's own error, an `ASError`.
nonisolated protocol AccessorySession: Sendable {
  /// Starts the session. `handler` is called on `queue`.
  func activate(
    on queue: DispatchSerialQueue, handler: @escaping @Sendable (AccessoryEvent) -> Void)

  /// The devices set up, once the session is activated.
  var accessories: [Accessory] { get }

  /// Shows the picker, searching for devices that list the service `pairingId`. It returns once the
  /// picker is up, and each device found arrives as an event.
  func showPicker(pairingId: UInt16) async throws

  /// Offers `items`, all there are, in the open picker. It takes a completion so that updates go
  /// out in the order they are made.
  func updatePicker(
    showing items: [PickerItem], completion: @escaping @Sendable ((any Error)?) -> Void)

  /// Removes a device set up, once iOS has asked the operator.
  func remove(_ identifier: UUID) async throws
}

nonisolated extension UInt16 {
  /// A 16-bit Bluetooth UUID as CoreBluetooth and the Info.plist spell it: `5750`.
  var uuidString: String { String(format: "%04X", self) }
}

/// The accessory session of the system.
nonisolated struct SystemAccessorySession: AccessorySession {
  private let session = ASAccessorySession()

  /// Each event is put on `queue` here too: a simulator's session reports itself invalidated on the
  /// main queue, whatever queue it was given.
  func activate(
    on queue: DispatchSerialQueue, handler: @escaping @Sendable (AccessoryEvent) -> Void
  ) {
    session.activate(on: queue) { event in
      guard let event = AccessoryEvent(event) else { return }
      queue.async { handler(event) }
    }
  }

  var accessories: [Accessory] { session.accessories.compactMap(Accessory.init) }

  func showPicker(pairingId: UInt16) async throws {
    session.pickerDisplaySettings = Self.pickerSettings
    try await session.showPicker(for: [Self.pickerItem(pairingId: pairingId)])
  }

  func updatePicker(
    showing items: [PickerItem], completion: @escaping @Sendable ((any Error)?) -> Void
  ) {
    let shown = items.compactMap { item in
      (item.device.handle as? ASDiscoveredAccessory).map {
        ASDiscoveredDisplayItem(name: item.label, productImage: Self.productImage, accessory: $0)
      }
    }
    session.updatePicker(showing: shown, completionHandler: completion)
  }

  func remove(_ identifier: UUID) async throws {
    let accessory = session.accessories.first { $0.bluetoothIdentifier == identifier }
    if let accessory { try await session.removeAccessory(accessory) }
  }

  /// Has each device found handed to the app, which labels it.
  static var pickerSettings: ASPickerDisplaySettings {
    let settings = ASPickerDisplaySettings.default
    settings.options = .filterDiscoveryResults
    return settings
  }

  /// What the picker searches for. It matches on the pairing UUID alone, which a device lists only
  /// while its pairing window is open (`docs/ios-bluetooth-findings.md` § "What the picker
  /// matches").
  static func pickerItem(pairingId: UInt16) -> ASPickerDisplayItem {
    let descriptor = ASDiscoveryDescriptor()
    descriptor.bluetoothServiceUUID = CBUUID(string: pairingId.uuidString)
    descriptor.supportedOptions = .bluetoothPairingLE
    return ASPickerDisplayItem(
      name: String(localized: "wartui device"), productImage: productImage, descriptor: descriptor)
  }

  /// The picker takes an image and no SF Symbol, so the symbol is drawn into one, once.
  private static let productImage: UIImage = {
    let symbol = UIImage(systemName: "antenna.radiowaves.left.and.right")?
      .withTintColor(UIColor(Color.wifi))
    return UIGraphicsImageRenderer(size: CGSize(width: 180, height: 120)).image { _ in
      guard let symbol else { return }
      symbol.draw(in: fitting(symbol.size, in: CGRect(x: 40, y: 20, width: 100, height: 80)))
    }
  }()

  /// The largest rectangle of `size`'s aspect ratio within `bounds`, centered there.
  static func fitting(_ size: CGSize, in bounds: CGRect) -> CGRect {
    let scale = min(bounds.width / size.width, bounds.height / size.height)
    let (width, height) = (size.width * scale, size.height * scale)
    return CGRect(
      x: bounds.midX - width / 2, y: bounds.midY - height / 2, width: width, height: height)
  }
}

nonisolated extension Accessory {
  /// Nil for an accessory with no Bluetooth identifier. One set up over Bluetooth has one.
  fileprivate init?(_ accessory: ASAccessory) {
    guard let identifier = accessory.bluetoothIdentifier else { return nil }
    self.init(identifier: identifier, label: accessory.displayName)
  }
}

nonisolated extension DiscoveredDevice {
  fileprivate init(_ accessory: ASDiscoveredAccessory) {
    self.init(
      serviceData: ServiceData.read(accessory.bluetoothAdvertisementData ?? [:]), handle: accessory)
  }
}

nonisolated extension AccessoryEvent {
  /// Nil for an event the app has no use for.
  fileprivate init?(_ event: ASAccessoryEvent) {
    switch event.eventType {
    case .activated: self = .activated
    case .invalidated: self = .invalidated(event.error)
    case .accessoryDiscovered:
      guard let found = event.accessory as? ASDiscoveredAccessory else { return nil }
      self = .discovered(DiscoveredDevice(found))
    case .accessoryAdded:
      guard let added = event.accessory.flatMap(Accessory.init) else { return nil }
      self = .added(added)
    case .accessoryRemoved:
      guard let removed = event.accessory.flatMap(Accessory.init) else { return nil }
      self = .removed(removed)
    case .pickerSetupFailed: self = .setupFailed(event.error)
    case .pickerDidDismiss: self = .pickerDismissed
    case .unknown, .migrationComplete, .accessoryChanged, .pickerDidPresent, .pickerSetupBridging,
      .pickerSetupPairing, .pickerSetupRename:
      return nil
    @unknown default: return nil
    }
  }
}
