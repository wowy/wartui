import WartuiCore

/// A place on the carrier, and the node in it, or nil with none.
nonisolated struct CarrierPlace<Node: Equatable & Sendable>: Identifiable, Equatable, Sendable {
  /// The place, from 0.
  let id: Int
  let node: Node?

  /// A place for each of the carrier's `slots`, each node in its own, which `tile` reads. With no
  /// carrier there are no places to leave empty, so each node has one, in the core's order.
  static func row(slots: UInt8, nodes: [Node], tile: (Node) -> UInt8) -> [CarrierPlace] {
    if slots == 0 {
      return nodes.enumerated().map { CarrierPlace(id: $0.offset, node: $0.element) }
    }
    return (0..<slots).map { slot in
      CarrierPlace(id: Int(slot), node: nodes.first { tile($0) == slot })
    }
  }
}
