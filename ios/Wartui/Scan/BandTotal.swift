import Foundation
import WartuiCore

/// A band's unique Wi-Fi count, as the counts card and the summary draw it.
nonisolated struct BandTotal: Equatable, Sendable {
  let name: String
  let unique: UInt64

  /// The bands the app draws, in order.
  ///
  /// It leaves out `ghz6`, which is always zero here: the nodes tune 2.4 and 5 GHz, and the app has
  /// no Wi-Fi source of its own. A source that hears 6 GHz adds its band to this list.
  static func drawn(from totals: WifiBandTotals) -> [BandTotal] {
    [
      BandTotal(name: String(localized: "2.4 GHz"), unique: totals.ghz24),
      BandTotal(name: String(localized: "5 GHz"), unique: totals.ghz5),
    ]
  }
}
