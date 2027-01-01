import SwiftUI
import WartuiCore

/// The device at a glance: its link, firmware, health and pairings, and a gear that opens its
/// settings.
struct DeviceCard: View {
  let card: BridgeCard
  /// What the gear does. The card has no gear without it.
  var openSettings: (() -> Void)?

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      if let openSettings {
        HStack(alignment: .top, spacing: 14) {
          nameAndLink.frame(minHeight: SettingsButton.side)
          SettingsButton(action: openSettings)
        }
        // The gear is taller than the line beside it, so it reaches into the card's padding.
        .padding(.top, -12)
        .padding(.trailing, -6)
      } else {
        nameAndLink
      }
      DeviceLines(lines: [card.firmware, card.uptime])
      DeviceLines(lines: [card.temperature, card.fan].compactMap(\.self))
      if let sd = card.sd { TonedText(sd) }
      TonedText(card.bonds)
    }
    .padding(Layout.cardPadding)
    .frame(maxWidth: .infinity, alignment: .leading)
    .glassCard()
  }

  private var nameAndLink: some View {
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
      .frame(maxWidth: .infinity, alignment: .leading)
    }
  }
}

/// The gear, in a circle of the system's glass.
private struct SettingsButton: View {
  static let side: CGFloat = 44

  let action: () -> Void

  var body: some View {
    Button(action: action) {
      Label("device settings", systemImage: "gearshape")
        .labelStyle(.iconOnly)
        // The glass adds its own margin, which brings the circle to `side`.
        .frame(minWidth: 30, minHeight: 30)
    }
    .buttonStyle(.glass)
    .buttonBorderShape(.circle)
    .themeFont(.button)
    .foregroundStyle(.text)
    .frame(minWidth: Self.side, minHeight: Self.side)
  }
}

/// Lines that share a row while they fit.
struct DeviceLines: View {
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

#if DEBUG
  #Preview {
    if let card = SampleModel.connected.device.bridge {
      GlassEffectContainer {
        VStack(spacing: 12) {
          DeviceCard(card: card) {}
          DeviceCard(card: card)
        }
      }
      .padding()
      .themeFont(.body)
      .foregroundStyle(.text)
      .screenGround()
      .tint(.wifi)
    }
  }
#endif
