import Foundation
import WartuiCore

nonisolated extension SettingsModel {
  /// The device's rows, in the core's order. The phone's are not on the device's sheet.
  var deviceRows: [RowCard] { rows.filter { $0.group == .bridge } }

  /// The buttons the sheet's bar shows.
  var bar: DeviceSettingsBar { dirty ? .discardAndApply : .done }
}

/// The buttons in the bar of the device's settings.
nonisolated enum DeviceSettingsBar: Equatable, Sendable {
  /// DONE, which closes the sheet.
  case done
  /// DISCARD and APPLY, one of which settles what is staged before the sheet can close.
  case discardAndApply
}

nonisolated extension SettingsRow {
  /// What the device's sheet calls the row, or nil for a row of the phone's.
  var deviceLabel: LocalizedStringResource? {
    switch self {
    case .pool: "channels"
    case .planner: "scan plan"
    case .sparseNodes: "sparse nodes"
    case .fan: "fan"
    case .wardriveEsp: "wardrive esp"
    case .sdLog: "sd debug log"
    case .sdSpeed: "sd speed"
    case .gpsRate: "gps update rate"
    case .rememberBridge, .waitForFix: nil
    }
  }
}

nonisolated extension RowCard {
  /// What a step by `delta` does, or nil where the core takes none that way.
  func step(by delta: Int8, send: @escaping (SettingsIntent) -> Void) -> (() -> Void)? {
    guard delta < 0 ? canStepDown : canStepUp else { return nil }
    return { send(.step(row: row, delta: delta)) }
  }
}

/// What FORGET ALL PAIRINGS asks, in the core's words.
nonisolated struct ForgetQuestion: Equatable, Sendable {
  let title: String
  /// What follows a yes, a paragraph for each of the core's lines.
  let message: String

  init(_ card: BridgeCard) {
    let lines = card.forgetConfirm.map(\.text)
    title = lines.first ?? ""
    message = lines.dropFirst().joined(separator: "\n\n")
  }
}

nonisolated extension HostForm {
  /// How to pair another host. The device takes one connection, so this one has to let it go first.
  var pairingFooter: LocalizedStringResource {
    switch self {
    case .phone:
      """
      to pair another phone or computer, disconnect this iPhone, power-cycle the device, then pair \
      within 2 minutes.
      """
    case .tablet:
      """
      to pair another phone or computer, disconnect this iPad, power-cycle the device, then pair \
      within 2 minutes.
      """
    }
  }

  /// What FORGET ALL PAIRINGS does.
  var forgetFooter: LocalizedStringResource {
    switch self {
    case .phone:
      """
      the device forgets every phone and computer, this iPhone included. you then pair each one \
      again.
      """
    case .tablet:
      """
      the device forgets every phone and computer, this iPad included. you then pair each one again.
      """
    }
  }
}
