import SwiftUI
import WartuiCore

/// The device at a glance: its link, firmware, health and bonds.
struct DeviceCard: View {
  let card: BridgeCard

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      ViewThatFits(in: .horizontal) {
        HStack {
          TonedText(card.name)
          Spacer(minLength: 16)
          TonedText(card.link)
        }
        VStack(alignment: .leading, spacing: 8) {
          TonedText(card.name)
          TonedText(card.link)
        }
      }
      DeviceLines(lines: [card.firmware, card.uptime])
      DeviceLines(lines: [card.temperature, card.fan].compactMap(\.self))
      if let sd = card.sd { TonedText(sd) }
      TonedText(card.bonds)
    }
    .padding(Layout.cardPadding)
    .frame(maxWidth: .infinity, alignment: .leading)
    .glassCard(.lineCard)
  }
}

/// Lines that share a row while they fit.
private struct DeviceLines: View {
  let lines: [TextLine]

  var body: some View {
    if !lines.isEmpty {
      ViewThatFits(in: .horizontal) {
        HStack(spacing: 16) { each }
        VStack(alignment: .leading, spacing: 8) { each }
      }
    }
  }

  private var each: some View {
    ForEach(Array(lines.enumerated()), id: \.offset) { _, line in TonedText(line) }
  }
}
