import Foundation
import WartuiCore

/// The app's tabs, in the order they stand.
enum AppTab: CaseIterable {
  case device
  case scan
  case map
  case captures
  case settings

  /// The tab the app opens on: Scan with a device up, or in a capture with no device, its summary
  /// included, and Device otherwise.
  static func first(for model: AppModel) -> AppTab {
    model.link.up || model.isInCaptureWithNoDevice ? .scan : .device
  }

  var title: LocalizedStringResource {
    switch self {
    case .device: "Device"
    case .scan: "Scan"
    case .map: "Map"
    case .captures: "Captures"
    case .settings: "Settings"
    }
  }

  /// Its SF Symbol.
  var symbol: String {
    switch self {
    case .device: "cpu"
    case .scan: "antenna.radiowaves.left.and.right"
    case .map: "map"
    case .captures: "tray.full"
    case .settings: "gearshape"
    }
  }
}

nonisolated extension AppModel {
  /// A capture with no device runs, from its start until the operator leaves its summary. The
  /// link's kind says there is no device: a capture over one passes through the same stages.
  fileprivate var isInCaptureWithNoDevice: Bool {
    switch stage {
    case .waitingForFix, .scanning, .stopping, .summary: link.kind == nil
    case .noBridge, .connecting, .idle, .updating: false
    }
  }
}
