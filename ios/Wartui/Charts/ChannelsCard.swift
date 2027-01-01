import SwiftUI
import WartuiCore

/// How the channel bars are drawn.
enum ChannelsStyle: String, CaseIterable, Sendable {
  /// Flat bars that glow.
  case glow
  /// Boxes in rows, one row for each run of channels.
  case boxes
}

/// The Scan tab's channel bars, on a card with a switch between the two styles.
struct ChannelsCard: View {
  let bars: [ChannelBar]
  /// The band's name for each run of channels, in order. With none, no name is drawn.
  var bandNames: [String] = []
  @Binding var style: ChannelsStyle

  @Environment(\.horizontalSizeClass) private var sizeClass

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      header
      chart
        .frame(height: sizeClass == .regular ? 220 : 150)
    }
    .padding(Layout.cardPadding)
    .glassCard()
  }

  private var header: some View {
    HStack {
      // The caption goes under the title where text is too large for the two side by side.
      ViewThatFits(in: .horizontal) {
        HStack(alignment: .firstTextBaseline, spacing: 12) { titles }
        VStack(alignment: .leading) { titles }
      }
      Spacer(minLength: 8)
      Picker("chart style", selection: $style) {
        Text("2D").tag(ChannelsStyle.glow)
        Text("3D").tag(ChannelsStyle.boxes)
      }
      .pickerStyle(.segmented)
      .labelsHidden()
      .controlSize(.small)
      .fixedSize()
      .accessibilityIdentifier("channels-style")
    }
  }

  @ViewBuilder private var titles: some View {
    Text("channels").themeFont(.body).foregroundStyle(.text).accessibilityAddTraits(.isHeader)
    Text("wifi sightings").themeFont(.body).foregroundStyle(.textTertiary)
  }

  @ViewBuilder private var chart: some View {
    let bands = ChannelBand.split(bars, names: bandNames)
    switch style {
    case .glow:
      ChannelsGlowChart(bands: bands)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("wifi sightings by channel")
        .accessibilityIdentifier("channels-glow")
    case .boxes:
      Channels3DChart(bands: bands)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("wifi sightings by channel")
        .accessibilityChartDescriptor(ChannelsDescriptor(bands: bands))
        .accessibilityIdentifier("channels-boxes")
    }
  }
}

#if DEBUG
  #Preview {
    @Previewable @State var style = ChannelsStyle.glow
    ChannelsCard(bars: SampleBars.bars, bandNames: SampleBars.names, style: $style)
      .padding()
      .screenGround()
  }
#endif
