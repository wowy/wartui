import Charts
import SwiftUI

/// The channel bars in the glow style: flat bars that shine, the bands' runs side by side.
struct ChannelsGlowChart: View {
  let bands: [ChannelBand]

  /// Between the baseline and a band's name: the channel numbers' line, which grows with them.
  @ScaledMetric(relativeTo: .caption2) private var bandNameDrop: CGFloat = 20

  var body: some View {
    Chart(bands) { band in
      ForEach(band.bars) { bar in
        BarMark(
          x: .value("channel", Self.slot(of: bar)),
          y: .value("sightings", bar.sightings),
          width: .ratio(0.55)
        )
        .foregroundStyle(
          LinearGradient(
            colors: [.wifi, .wifi.opacity(0.3)], startPoint: .top, endPoint: .bottom)
        )
        .clipShape(UnevenRoundedRectangle(topLeadingRadius: 2, topTrailingRadius: 2))
        .accessibilityLabel(ChannelText.channel(bar.channel, in: band))
        .accessibilityValue(ChannelText.sightings(bar.sightings))
      }
    }
    .chartPlotStyle { plot in
      plot.glow(.wifi.opacity(0.67), radius: 8)
    }
    .chartXScale(domain: slots)
    .chartXAxis {
      AxisMarks(values: numbered.map(Self.slot)) { value in
        if let bar = bar(at: value) {
          // A band's start keeps its number where a guide beside it has no room for one.
          AxisValueLabel(
            centered: false, anchor: .top,
            collisionResolution: .greedy(priority: bar.startsBand ? 1 : 0, minimumSpacing: 4)
          ) {
            Text(verbatim: "\(bar.channel)")
              .themeFont(.label)
              .foregroundStyle(.textSecondary)
          }
        }
      }
      AxisMarks(values: named.map(\.slot)) { value in
        if let name = named.first(where: { $0.slot == value.as(String.self) })?.name {
          AxisValueLabel(
            centered: false, anchor: .top, collisionResolution: .disabled,
            verticalSpacing: bandNameDrop
          ) {
            Text(verbatim: name)
              .themeFont(.label)
              .foregroundStyle(.textTertiary)
          }
        }
      }
    }
    .chartYAxis {
      AxisMarks(values: [0]) {
        AxisGridLine().foregroundStyle(.hairline)
      }
    }
  }

  /// Every bar's slot along the x axis, with an empty two between runs.
  private var slots: [String] {
    bands.flatMap { band in
      let gap = band.id == 0 ? [] : ["gap \(band.id) a", "gap \(band.id) b"]
      return gap + band.bars.map(Self.slot)
    }
  }

  private static func slot(of bar: ChannelBand.Bar) -> String {
    String(bar.id)
  }

  private var numbered: [ChannelBand.Bar] {
    bands.flatMap(\.bars).filter(\.isLabeled)
  }

  private func bar(at value: AxisValue) -> ChannelBand.Bar? {
    numbered.first { Self.slot(of: $0) == value.as(String.self) }
  }

  /// Each band's name, with the slot it is centered under: the middle of all its runs, which can
  /// be an empty slot between two.
  private var named: [(name: String, slot: String)] {
    let slots = slots
    return BandLabel.labels(for: bands).compactMap { label in
      guard let first = slots.firstIndex(of: String(label.places.lowerBound)),
        let last = slots.firstIndex(of: String(label.places.upperBound))
      else { return nil }
      return (label.name, slots[(first + last) / 2])
    }
  }
}
