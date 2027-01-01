import AccessorySetupKit
import Foundation
import WartuiCore

/// A pick, from its request until its answer.
nonisolated struct Picking {
  let request: UInt64
  /// What the picker offers, in the order found, each with its octets.
  ///
  /// A device found has no identifier, and the one added has no service data. The label is what the
  /// two share, so it is what finds the octets of the one added.
  var offered: [(item: PickerItem, octets: Data)] = []
  /// The device set up, which the answer names once the picker is gone.
  var added: Heard?
  /// Removes a device and shows the picker. It ends with the picker up or the answer given, or stays
  /// in the call when iOS never shows the picker, after the answer. Nothing cancels it: the binding
  /// has no call that ends a pick.
  var opening: Task<Void, Never>?
}

extension BluetoothDriver: PickerDriver {
  nonisolated func pick(request: UInt64, again: String?) {
    start(request) { driver in
      driver.picking = Picking(request: request)
      driver.picking?.opening = Task { await driver.openPicker(for: request, again: again) }
    }
  }

  /// How long iOS has to show the picker. It takes about 0.1 s. It can also give no answer at all,
  /// at every try until the phone restarts (`docs/ios-bluetooth-findings.md`).
  static let showWithin = Duration.seconds(5)

  /// Shows the picker, first removing the device whose key is `again`, which the picker leaves out
  /// while it is set up.
  private func openPicker(for request: UInt64, again: String?) async {
    if let accessory = accessory(for: again) {
      do {
        try await session.remove(accessory.identifier)
      } catch {
        switch (error as? ASError)?.code {
        case .userCancelled, .userRestricted: finishPicking(.picked(device: nil))
        default:
          finishPicking(.failed(error: .failure(.other, step: "removing the accessory", error)))
        }
        return
      }
      // iOS's question about the removal can still hold the scene inactive, and it shows no picker
      // over one.
      await scenes.waitUntilActive()
    }

    let limit = Task { await giveUpShowing(request) }
    defer { limit.cancel() }
    do {
      try await session.showPicker(pairingId: pairingUuid())
    } catch {
      // The pick may have been given up, and another begun.
      guard picking?.request == request else { return }
      // No dismissal follows a picker that was not shown.
      switch (error as? ASError)?.code {
      case .userCancelled: finishPicking(.picked(device: nil))
      default: finishPicking(.failed(error: .failure(.other, step: "showing the picker", error)))
      }
    }
  }

  /// Answers `request` with a failure once the picker has been too long in coming.
  private func giveUpShowing(_ request: UInt64) async {
    try? await clock.sleep(for: Self.showWithin)
    guard !Task.isCancelled, picking?.request == request else { return }
    let error = RadioError(kind: .other, text: "showing the picker failed: iOS gave no answer")
    finishPicking(.failed(error: error))
  }

  private func accessory(for key: String?) -> Accessory? {
    guard let key else { return nil }
    return session.accessories.first { ids.octets(for: $0.identifier).map(DeviceLabel.key) == key }
  }

  /// Offers a device the picker found under its own name. One that lists no octets is no wartui
  /// device, and is left out. The log says so, since the operator sees only an empty picker.
  func offer(_ device: DiscoveredDevice) {
    guard var picking else { return }
    guard let octets = device.serviceData[linkUuids().id.uuidString], octets.count == 2 else {
      log.warn("the picker left out a device that lists no octets")
      return
    }
    let item = PickerItem(label: DeviceLabel.name(octets), device: device)
    if let index = picking.offered.firstIndex(where: { $0.item.label == item.label }) {
      picking.offered[index].item = item
    } else {
      picking.offered.append((item, octets))
    }
    self.picking = picking
    session.updatePicker(showing: picking.offered.map(\.item)) { [log] error in
      if let error { log.warn(step: "updating the picker", error: error) }
    }
  }

  /// Keeps the octets of the device the picker set up, by the identifier it has from now on.
  func keep(_ accessory: Accessory) {
    guard let offered = picking?.offered else { return }
    guard let octets = offered.first(where: { $0.item.label == accessory.label })?.octets else {
      log.warn("a device set up in the picker matches no label offered")
      return
    }
    ids.save(octets, for: accessory.identifier)
    picking?.added = Heard(
      peer: accessory.identifier.uuidString, id: octets, name: accessory.label, live: true)
  }

  /// Answers the pick, unless it has been answered.
  func finishPicking(_ outcome: Completion) {
    guard let request = picking?.request else { return }
    picking = nil
    answer(request, outcome)
  }
}
