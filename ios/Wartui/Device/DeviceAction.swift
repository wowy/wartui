import Foundation
import WartuiCore

/// What the Device tab is about.
nonisolated enum DevicePhase: Equatable, Sendable {
  case noDevice
  case connecting
  /// A device is connected, whether its link is up or down.
  case connected

  /// The app starts no capture without a device, so a capture's stages have one.
  init(_ stage: Stage) {
    switch stage {
    case .noBridge: self = .noDevice
    case .connecting: self = .connecting
    case .idle, .waitingForFix, .scanning, .stopping, .summary, .updating: self = .connected
    }
  }
}

/// A button under the Device tab's content.
nonisolated enum DeviceAction: Hashable, Sendable {
  case findDevices
  /// A debug build's alone.
  case simulate
  case cancel
  case disconnect

  /// The buttons a phase shows, in the order they stand.
  static func shown(in phase: DevicePhase) -> [DeviceAction] {
    switch phase {
    case .noDevice:
      #if DEBUG
        [.findDevices, .simulate]
      #else
        [.findDevices]
      #endif
    case .connecting: [.cancel]
    case .connected: [.disconnect]
    }
  }

  /// What a tap asks the core for.
  var intent: DeviceIntent {
    switch self {
    case .findDevices: .findBridges
    // Every place of the largest carrier filled. Its captures are test data.
    case .simulate: .simulate(nodes: 14)
    case .cancel, .disconnect: .disconnect
    }
  }

  /// Whether the button takes no tap.
  func isLocked(in device: DeviceModel) -> Bool {
    switch self {
    case .findDevices: device.connect.isLocked
    case .simulate, .cancel, .disconnect: false
    }
  }

  /// Whether the button is the screen's green one. TRY AGAIN is while the problem card shows it.
  func isGreen(in device: DeviceModel) -> Bool {
    switch self {
    case .findDevices: device.connect.problem?.retry == nil
    case .simulate, .cancel, .disconnect: false
    }
  }

  /// The line beside the button.
  func hint(in device: DeviceModel) -> TextLine? {
    switch self {
    case .findDevices: device.connect.findHint
    case .simulate, .cancel, .disconnect: nil
    }
  }

  /// What to ask before the tap is sent, or nil to send it at once.
  func question(in device: DeviceModel) -> TextLine? {
    switch self {
    case .disconnect: device.disconnectConfirm
    case .findDevices, .simulate, .cancel: nil
    }
  }

  func title(in device: DeviceModel) -> LocalizedStringResource {
    switch self {
    case .findDevices:
      if let seconds = device.connect.retryInS {
        "FIND DEVICES IN \(Int(seconds)) S"
      } else {
        "FIND DEVICES"
      }
    case .simulate: "SIMULATE"
    case .cancel: "CANCEL"
    case .disconnect: "DISCONNECT"
    }
  }
}

nonisolated extension ConnectModel {
  /// Whether everything that searches or connects takes no tap: a search runs, or one has to wait.
  var isLocked: Bool { searching || retryInS != nil }
}

nonisolated extension NearbyBridge {
  /// What a tap on the device asks the core for.
  var connect: DeviceIntent { .connect(bridge: key) }
}

nonisolated extension Problem {
  /// What TRY AGAIN asks the core for, or nil where it does not show. A problem that names no device
  /// came from a search, and FIND DEVICES tries that again.
  var retry: DeviceIntent? {
    guard let bridge, remedy.takesRetry else { return nil }
    return .connect(bridge: bridge)
  }
}

nonisolated extension Remedy {
  /// Whether trying again is the fix, or what follows it.
  fileprivate var takesRetry: Bool {
    switch self {
    case .retry, .turnBluetoothOn, .grantBluetooth, .powerCycleBridge, .forgetInSystemSettings,
      .grantLocation, .turnLocationOn:
      true
    case .wait, .acceptPairing, .updateBridge, .updateApp: false
    }
  }
}
