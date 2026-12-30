import Accessibility
import SwiftUI

/// The words a channel chart is read with.
nonisolated enum ChannelText {
  /// A channel, with its band's name where it has one: a number alone can be in two bands.
  static func channel(_ channel: UInt8, in band: ChannelBand) -> String {
    if let name = band.name {
      String(localized: "channel \(Int(channel)), \(name)")
    } else {
      String(localized: "channel \(Int(channel))")
    }
  }

  static func sightings(_ count: UInt64) -> String {
    String(localized: "\(Int(clamping: count)) sightings")
  }
}

/// The 3D chart as VoiceOver's audio graph reads it: a series for each run of channels. A 3D mark
/// carries no label of its own.
nonisolated struct ChannelsDescriptor: AXChartDescriptorRepresentable {
  let bands: [ChannelBand]

  func makeChartDescriptor() -> AXChartDescriptor {
    // A bar's place rather than its channel, which repeats across bands.
    var channels: [Int: String] = [:]
    for band in bands {
      for bar in band.bars { channels[bar.id] = ChannelText.channel(bar.channel, in: band) }
    }
    let highest = bands.flatMap(\.bars).map(\.sightings).max() ?? 0
    return AXChartDescriptor(
      title: String(localized: "channels"),
      summary: nil,
      xAxis: AXNumericDataAxisDescriptor(
        title: String(localized: "channel"),
        range: 0...Double(max(channels.count - 1, 0)),
        gridlinePositions: []
      ) { [channels] place in channels[Int(place.rounded())] ?? "" },
      yAxis: AXNumericDataAxisDescriptor(
        title: String(localized: "wifi sightings"),
        range: 0...Double(highest),
        gridlinePositions: []
      ) { ChannelText.sightings(UInt64(max(0, $0))) },
      series: bands.map { band in
        AXDataSeriesDescriptor(
          name: band.runName ?? "",
          isContinuous: false,
          dataPoints: band.bars.map { bar in
            AXDataPoint(
              x: Double(bar.id), y: Double(bar.sightings), label: channels[bar.id])
          })
      })
  }

  /// Without it the graph keeps the first counts it was given.
  func updateChartDescriptor(_ descriptor: AXChartDescriptor) {
    let latest = makeChartDescriptor()
    descriptor.xAxis = latest.xAxis
    descriptor.yAxis = latest.yAxis
    descriptor.series = latest.series
  }
}
