import Foundation
import WartuiCore

/// The Scan tab's own words. The core words every other line.
nonisolated enum ScanText {
  /// A capture's length as a clock reads it: `1:02:03`.
  static func clock(_ seconds: UInt64) -> String {
    Duration.seconds(Int64(clamping: seconds)).formatted(.time(pattern: .hourMinuteSecond))
  }

  /// The bands' names for the channel chart, in its order.
  ///
  /// The core marks where a band starts and does not name it, and it marks three starts at 5 GHz,
  /// where the channels run in three blocks. The nodes tune 2.4 and 5 GHz alone.
  static func bandNames(of chart: [ChannelBar]) -> [String] {
    chart.filter(\.startsBand).map { bar in
      bar.channel < 36 ? String(localized: "2.4") : String(localized: "5 GHz")
    }
  }
}
