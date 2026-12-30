#if DEBUG
  import WartuiCore

  /// Channel bars for the gallery and the previews. The counts are made up.
  nonisolated enum SampleBars {
    static let names = ["2.4", "5 GHz", "6 GHz"]

    static let bars: [ChannelBar] =
      band(
        channels: Array(1...13), guides: [6, 11],
        sightings: [710, 210, 100, 140, 80, 820, 160, 90, 120, 250, 920, 130, 60])
      + band(
        channels: [
          36, 40, 44, 48, 52, 56, 60, 64, 100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140,
          144,
          149, 153, 157, 161, 165, 169, 173, 177,
        ], guides: [52, 100, 116, 132, 149],
        sightings: [
          390, 350, 470, 440, 140, 100, 160, 90, 510, 240, 210, 180, 290, 140, 100, 80, 130, 70, 90,
          60, 600, 540, 670, 560, 510, 120, 70, 40,
        ])
      + band(
        channels: Array(stride(from: 1, through: 93, by: 4)), guides: [],
        sightings: [
          140, 220, 90, 360, 70, 160, 100, 50, 250, 80, 60, 130, 50, 70, 30, 190, 60, 40, 110, 50,
          30, 80, 40, 20,
        ])

    /// The bars as the core sends them: every channel a node tunes, with 5 GHz in its three blocks.
    static let scan: [ChannelBar] =
      band(
        channels: Array(1...13), guides: [6, 11],
        sightings: [710, 210, 100, 140, 80, 820, 160, 90, 120, 250, 920, 130, 60])
      + band(
        channels: [36, 40, 44, 48, 52, 56, 60, 64], guides: [52],
        sightings: [390, 350, 470, 440, 140, 100, 160, 90])
      + band(
        channels: Array(stride(from: 100, through: 144, by: 4)), guides: [116, 132],
        sightings: [510, 240, 210, 180, 290, 140, 100, 80, 130, 70, 90, 60])
      + band(
        channels: Array(stride(from: 149, through: 177, by: 4)), guides: [165],
        sightings: [600, 540, 670, 560, 510, 120, 70, 40])

    private static func band(
      channels: [UInt8], guides: Set<UInt8>, sightings: [UInt64]
    ) -> [ChannelBar] {
      zip(channels, sightings).map { channel, sightings in
        ChannelBar(
          channel: channel,
          sightings: sightings,
          startsBand: channel == channels.first,
          guide: guides.contains(channel))
      }
    }
  }
#endif
