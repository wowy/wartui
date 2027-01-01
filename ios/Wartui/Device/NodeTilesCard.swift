import SwiftUI
import WartuiCore

/// The device's nodes: how many are well, and a tile for each place on the carrier, which opens its
/// node.
struct NodeTilesCard: View {
  let line: TextLine
  let places: [CarrierPlace<NodeCard>]
  /// Takes the node's `slot`.
  let open: (UInt8) -> Void

  @Environment(\.dynamicTypeSize) private var typeSize
  /// Wide enough for `N14` at the accessibility text sizes.
  @ScaledMetric(relativeTo: .footnote) private var largeTile = 28.0

  private static let gap: CGFloat = 6

  var body: some View {
    GroupBox {
      if !places.isEmpty {
        LazyVGrid(columns: columns, spacing: Self.gap) {
          ForEach(places) { place in
            if let node = place.node {
              NodeTile(node: node) { open(node.slot) }
            } else {
              EmptyTile()
            }
          }
        }
      }
    } label: {
      TonedText(line)
    }
    .groupBoxStyle(.glassCard)
  }

  /// Seven, as half of the largest carrier is, or as many as its labels fit in at the accessibility
  /// text sizes.
  private var columns: [GridItem] {
    typeSize.isAccessibilitySize
      ? [GridItem(.adaptive(minimum: largeTile), spacing: Self.gap)]
      : Array(repeating: GridItem(.flexible(), spacing: Self.gap), count: 7)
  }
}

private enum Tile {
  static let height: CGFloat = 44
  static let shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
}

private struct NodeTile: View {
  let node: NodeCard
  let open: () -> Void

  var body: some View {
    let color = node.status.tone.color
    Button(action: open) {
      VStack(spacing: 2) {
        Text(verbatim: node.label).themeFont(.body)
        if node.isMarked {
          Image(systemName: "exclamationmark.triangle.fill").themeFont(.label)
        }
      }
      .foregroundStyle(color)
      .frame(maxWidth: .infinity, minHeight: Tile.height)
      .background(color.opacity(0.2), in: Tile.shape)
      .contentShape([.interaction, .hoverEffect], Tile.shape)
    }
    // Plain, since a bordered button's own padding leaves no room for a label at this width.
    .buttonStyle(.plain)
    .hoverEffect()
    .accessibilityLabel(Text(verbatim: node.spoken))
  }
}

private struct EmptyTile: View {
  var body: some View {
    Tile.shape
      .strokeBorder(.hairline)
      .frame(minHeight: Tile.height)
      .accessibilityHidden(true)
  }
}

nonisolated extension DeviceModel {
  /// The tiles, in the order they stand.
  var places: [CarrierPlace<NodeCard>] {
    CarrierPlace.row(slots: slots, nodes: nodes, tile: \.tile)
  }
}

nonisolated extension NodeCard {
  /// How VoiceOver reads the tile, whose color is otherwise the only sign of some statuses.
  var spoken: String { "\(label), \(status.text)" }

  /// Whether the tile carries a mark beside its color.
  var isMarked: Bool {
    switch status.tone {
    case .warning, .fault: true
    case .text, .hint, .ok: false
    }
  }
}

#if DEBUG
  #Preview {
    let device = SampleModel.connected.device
    GlassEffectContainer {
      VStack(spacing: 12) {
        NodeTilesCard(line: device.nodesLine, places: device.places) { _ in }
        NodeTilesCard(line: SampleModel.noDevice.device.nodesLine, places: []) { _ in }
      }
    }
    .padding()
    .themeFont(.body)
    .foregroundStyle(.text)
    .screenGround()
  }
#endif
