import WartuiCore

/// The node the operator opened, by its `slot`, or none.
nonisolated struct NodeChoice: Equatable, Sendable {
  var slot: UInt8?

  func node(among nodes: [NodeCard]) -> NodeCard? {
    nodes.first { $0.slot == slot }
  }

  /// Lets go of a node that has left `nodes`, so one that comes back does not open by itself.
  mutating func keep(among nodes: [NodeCard]) {
    if node(among: nodes) == nil { slot = nil }
  }
}
