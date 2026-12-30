import Charts
import SwiftUI
import WartuiCore

/// One band's part of the unique Wi-Fi networks heard.
nonisolated struct BandShare: Identifiable, Equatable, Sendable {
  /// The band's place, 2.4 GHz first.
  let id: Int
  /// From 0 to 1. The shares add up to 1, or are all 0 with nothing heard.
  let share: Double

  /// Each drawn band's share of their totals together. A network heard on two bands counts in each,
  /// so the totals can add up to more than the unique count.
  static func shares(of bands: WifiBandTotals) -> [BandShare] {
    let totals = BandTotal.drawn(from: bands).map { Double($0.unique) }
    let all = totals.reduce(0, +)
    return totals.enumerated().map { place, total in
      BandShare(id: place, share: all > 0 ? total / all : 0)
    }
  }
}

/// The bands' shares as one bar, in Wi-Fi's color at a falling opacity.
///
/// Hidden from accessibility: the totals under it carry the numbers.
struct BandShares: View {
  let shares: [BandShare]

  private static let height: CGFloat = 4

  var body: some View {
    Chart(shares) { share in
      BarMark(
        x: .value("share", share.share), y: .value("row", "bands"), height: .fixed(Self.height)
      )
      .foregroundStyle(.wifi.opacity(1 - 0.3 * Double(share.id)))
    }
    .chartXScale(domain: 0...1)
    .chartXAxis(.hidden)
    .chartYAxis(.hidden)
    .chartLegend(.hidden)
    .frame(height: Self.height)
    .background(.hairline)
    .clipShape(.capsule)
    .accessibilityHidden(true)
  }
}

#Preview {
  VStack {
    BandShares(shares: BandShare.shares(of: WifiBandTotals(ghz24: 412, ghz5: 792, ghz6: 0)))
    BandShares(shares: BandShare.shares(of: WifiBandTotals(ghz24: 0, ghz5: 0, ghz6: 0)))
  }
  .padding()
  .screenGround()
}
