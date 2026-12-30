import SwiftUI
import WartuiCore

/// A place on the carrier: its node's tone, or nil with no node in it.
nonisolated struct NodePip: Identifiable, Equatable, Sendable {
  /// The place, from 0.
  let id: Int
  let tone: Tone?

  /// A pip for each of the carrier's `slots`, each node in its own place. With no carrier there are
  /// no places to leave empty, so each node has a pip, in the core's order.
  static func row(slots: UInt8, nodes: [NodeMark]) -> [NodePip] {
    if slots == 0 {
      return nodes.enumerated().map { NodePip(id: $0.offset, tone: $0.element.tone) }
    }
    return (0..<slots).map { slot in
      NodePip(id: Int(slot), tone: nodes.first { $0.tile == slot }?.tone)
    }
  }
}

/// The nodes in a line of words, with a pip for each place on the carrier beside it. A line too long
/// for that, such as one that names every node as a scan starts, stands over the pips.
///
/// Accessibility reads the line alone. It names each node that is not ok, so no pip's color is the
/// only sign of one.
struct NodesCard: View {
  let line: TextLine
  let pips: [NodePip]

  var body: some View {
    ViewThatFits(in: .horizontal) {
      HStack(spacing: 12) {
        TonedText(line)
        Spacer(minLength: 0)
        row
      }
      VStack(alignment: .leading, spacing: 12) {
        TonedText(line)
        row.frame(maxWidth: .infinity, alignment: .trailing)
      }
    }
    .padding(Layout.cardPadding)
    .glassCard(.lineCard)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: line.text))
    .accessibilityIdentifier("nodes")
  }

  private var row: some View {
    HStack(spacing: 4) {
      ForEach(pips) { Pip(tone: $0.tone) }
    }
  }
}

private struct Pip: View {
  let tone: Tone?

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: 2)
    Group {
      if let tone {
        shape.fill(tone.color)
      } else {
        shape.strokeBorder(.hairline)
      }
    }
    .frame(width: 9, height: 16)
  }
}

#Preview {
  VStack {
    NodesCard(
      line: TextLine(text: "2 of 3 ok   N4 stale", tone: .warning),
      pips: NodePip.row(
        slots: 10,
        nodes: [
          NodeMark(tile: 0, label: "N1", tone: .ok), NodeMark(tile: 1, label: "N2", tone: .ok),
          NodeMark(tile: 3, label: "N4", tone: .warning),
        ]))
  }
  .padding()
  .screenGround()
}
