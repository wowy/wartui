import CoreBluetooth
import Foundation
import WartuiCore

/// The radio's half of the driver's state: the central, its scan, and each peer's link.
nonisolated struct RadioState {
  /// Whether iOS's Bluetooth can be used.
  enum Power {
    /// iOS has not said, or has said it is off for less than `BluetoothDriver.offAfter`.
    case waiting
    case on
    case unusable(RadioError)
  }

  /// Nil until the first scan or connect that needs it.
  var central: (any Central)?
  var power = Power.waiting
  /// Runs while iOS says Bluetooth is off, until that is believed.
  var turningOff: Task<Void, Never>?

  /// The scan requests that wait for power.
  var waitingScans: [UInt64] = []
  var isScanning = false

  /// Each peer's current link.
  var links: [UUID: Link] = [:]
  /// Each peer's link that was let go of, until iOS says it ended.
  var leaving: [UUID: Leaving] = [:]
  /// Why each peer's last link ended, until the next connect to the peer.
  var ends: [UUID: RadioError] = [:]
  /// How often in a row each peer's link has dropped as one does whose bond the peer lost.
  var bondDrops: [UUID: Int] = [:]
  var lastSerial: UInt64 = 0
}

/// One link, and the requests waiting on it.
nonisolated struct Link {
  enum Phase {
    /// Not handed to iOS yet: it waits for power, or for the peer's last link to end.
    case waiting(request: UInt64)
    case connecting(request: UInt64, made: Bool)
    case up
  }

  /// What a request asks of the peer.
  enum Step {
    case discovery, subscription, write

    /// What the log calls it.
    var name: String {
      switch self {
      case .discovery: "discovering the link service"
      case .subscription: "subscribing to Up"
      case .write: "writing to Down"
      }
    }
  }

  struct Write {
    let request: UInt64
    let bytes: Data
    let withResponse: Bool
  }

  let id: LinkID
  var phase: Phase
  /// The peer has answered a discovery, whatever it offers.
  var hasDiscovered = false
  /// The requests iOS has, in the order asked. It answers each step's in that order.
  var asked: [(step: Step, request: UInt64)] = []
  /// The writes not handed to iOS yet, in the order asked.
  var unsent: [Write] = []

  var isUp: Bool {
    if case .up = phase { true } else { false }
  }

  var isWaiting: Bool {
    if case .waiting = phase { true } else { false }
  }

  /// Every request not answered yet.
  var unanswered: [UInt64] {
    let connect: [UInt64] =
      switch phase {
      case .waiting(let request), .connecting(let request, _): [request]
      case .up: []
      }
    return connect + asked.map(\.request) + unsent.map(\.request)
  }
}

/// A link let go of, until iOS says it ended.
nonisolated struct Leaving {
  let id: LinkID
  /// Runs while Up's notifications are being turned off, and disconnects when that takes too long.
  var unsubscribing: Task<Void, Never>?
}

nonisolated extension RadioErrorKind {
  /// The kind of a link's end.
  init(end error: (any Error)?) {
    self = Self.isLostBond(error) ? .peerForgotBond : .disconnected
  }

  /// The kind of a failure of `step` on a link.
  init(_ step: Link.Step, _ error: (any Error)?) {
    guard !Self.isLostBond(error) else {
      self = .peerForgotBond
      return
    }
    switch (step, (error as? CBATTError)?.code) {
    case (.subscription, .insufficientAuthentication), (.subscription, .insufficientEncryption),
      (.write, .insufficientAuthentication), (.write, .insufficientEncryption):
      self = .notBonded
    default: self = .other
    }
  }

  private static func isLostBond(_ error: (any Error)?) -> Bool {
    (error as? CBError)?.code == .peerRemovedPairingInformation
  }
}
