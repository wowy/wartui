import Foundation
import WartuiCore

/// A button on the Scan tab.
nonisolated enum ScanAction: Hashable, Sendable {
  case startWifi
  case startWifiBluetooth
  case startWithoutFix
  case stop
  case done

  /// The buttons a stage shows, in the order they stand.
  static func shown(at stage: Stage) -> [ScanAction] {
    switch stage {
    case .noBridge, .connecting, .idle, .updating: [.startWifi, .startWifiBluetooth]
    case .waitingForFix: [.startWithoutFix, .stop]
    case .scanning: [.stop]
    case .stopping: []
    case .summary: [.done]
    }
  }

  /// What a tap asks the core for. `utcOffsetS` is the phone's offset from UTC, which names a
  /// capture for its local second.
  func intent(utcOffsetS: Int32) -> ScanIntent {
    switch self {
    case .startWifi: .start(bluetooth: false, utcOffsetS: utcOffsetS)
    case .startWifiBluetooth: .start(bluetooth: true, utcOffsetS: utcOffsetS)
    case .startWithoutFix: .startWithoutFix
    case .stop: .stop
    case .done: .dismissSummary
    }
  }

  /// Whether a tap is asked about before it is sent. A stray one on a full-width STOP would end a
  /// drive's capture.
  var asksFirst: Bool { self == .stop }

  /// Why the button takes no tap, or nil when it takes one.
  func lock(in locks: StartLock) -> TextLine? {
    switch self {
    case .startWifi: locks.wifi
    case .startWifiBluetooth: locks.wifiBluetooth
    case .startWithoutFix, .stop, .done: nil
    }
  }

  /// The line under the button. Where both STARTs are locked for one reason, it stands once, under
  /// the second.
  func reason(in locks: StartLock) -> TextLine? {
    self == .startWifi && locks.wifi == locks.wifiBluetooth ? nil : lock(in: locks)
  }

  var title: LocalizedStringResource {
    switch self {
    case .startWifi: "START WIFI"
    case .startWifiBluetooth: "START WIFI + BT"
    case .startWithoutFix: "START WITHOUT A FIX"
    case .stop: "STOP"
    case .done: "DONE"
    }
  }
}
