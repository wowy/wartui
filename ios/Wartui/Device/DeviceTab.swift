import SwiftUI
import WartuiCore

/// The Device tab: the device's card, or with none, a debug build's way to a simulated one.
struct DeviceTab: View {
  let stage: Stage
  let link: TextLine
  let device: DeviceModel
  let send: (DeviceIntent) -> Void

  var body: some View {
    ActionScreen(link) {
      if let card = device.bridge { DeviceCard(card: card) }
    } actions: {
      #if DEBUG
        if stage == .noBridge {
          Button("SIMULATE") { send(.simulatedCarrier) }.buttonStyle(.secondaryAction)
        }
      #endif
    }
  }
}

#if DEBUG
  nonisolated extension DeviceIntent {
    /// A simulated device with every place of the largest carrier filled. Its captures are test
    /// data.
    static var simulatedCarrier: DeviceIntent { .simulate(nodes: 14) }
  }
#endif

/// The device at a glance: its link, firmware, health and bonds.
private struct DeviceCard: View {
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
