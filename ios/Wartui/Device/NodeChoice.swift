import WartuiCore

/// The node the operator opened, by its `slot`, or none.
///
/// It holds while the device is there, whether or not its node is among the core's. A capture's
/// start and its stop each begin a run with no nodes, and a node joins one as it reports, so a
/// missing node has not reported yet.
nonisolated struct NodeChoice: Equatable, Sendable {
  var slot: UInt8?

  /// The node to show, or nil until it has reported.
  func node(among nodes: [NodeCard]) -> NodeCard? {
    nodes.first { $0.slot == slot }
  }
}
