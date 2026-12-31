import Foundation
import WartuiCore

/// A run of channels in one band, in order. It begins at a bar with `startsBand`.
///
/// The binding marks where a run starts and does not name it, so a chart's caller does. A band can
/// have more than one run: 5 GHz has three.
nonisolated struct ChannelBand: Identifiable, Equatable, Sendable {
  /// A bar and its place among all of the chart's bars. A channel number repeats across bands, so
  /// the place identifies a bar.
  struct Bar: Identifiable, Equatable, Sendable {
    let id: Int
    let channel: UInt8
    let sightings: UInt64
    /// Whether the channel is worth a number under it: it starts a band, or is a guide.
    let isLabeled: Bool
    let startsBand: Bool
  }

  /// The run's place among the chart's.
  let id: Int
  /// The band's name, which every run of it has.
  let name: String?
  /// The run's own name: the band's, with the run's first channel after it where the band has
  /// another run.
  let runName: String?
  let bars: [Bar]

  /// Splits `bars` into runs. The first bar starts one whether or not it says so. `names` name
  /// the runs in order, and one past their end has none.
  static func split(_ bars: [ChannelBar], names: [String] = []) -> [ChannelBand] {
    var runs: [[Bar]] = []
    for (place, bar) in bars.enumerated() {
      let startsBand = bar.startsBand || runs.isEmpty
      if startsBand { runs.append([]) }
      runs[runs.endIndex - 1].append(
        Bar(
          id: place,
          channel: bar.channel,
          sightings: bar.sightings,
          isLabeled: startsBand || bar.guide,
          startsBand: startsBand))
    }
    return runs.enumerated().map { place, bars in
      let name = names.indices.contains(place) ? names[place] : nil
      var runName = name
      if let name, let first = bars.first, names.count(where: { $0 == name }) > 1 {
        runName = String(localized: "\(name) \(Int(first.channel))")
      }
      return ChannelBand(id: place, name: name, runName: runName, bars: bars)
    }
  }
}

/// A band's name, and the bars it stands under: from the first of its runs to the last.
nonisolated struct BandLabel: Equatable, Sendable {
  let name: String
  /// The places of the first bar and the last.
  private(set) var places: ClosedRange<Int>

  /// A label for each name, once, though its band has several runs side by side.
  static func labels(for bands: [ChannelBand]) -> [BandLabel] {
    var labels: [BandLabel] = []
    for band in bands {
      guard let name = band.name, let first = band.bars.first, let last = band.bars.last else {
        continue
      }
      if let open = labels.last, open.name == name {
        labels[labels.endIndex - 1].places = open.places.lowerBound...last.id
      } else {
        labels.append(BandLabel(name: name, places: first.id...last.id))
      }
    }
    return labels
  }
}

// Timing probe, never merged.
