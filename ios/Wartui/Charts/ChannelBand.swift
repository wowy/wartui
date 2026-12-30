import WartuiCore

/// The channels of one band, in order: a run of bars that begins at one with `startsBand`.
///
/// The binding marks where a band starts and does not name it, so a chart's caller does.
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

  /// The band's place among the chart's.
  let id: Int
  let name: String?
  let bars: [Bar]

  /// Splits `bars` into bands. The first bar starts one whether or not it says so. `names` name
  /// the bands in order, and a band past their end has none.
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
      ChannelBand(id: place, name: names.indices.contains(place) ? names[place] : nil, bars: bars)
    }
  }
}
