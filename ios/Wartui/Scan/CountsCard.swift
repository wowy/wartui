import SwiftUI
import WartuiCore

/// The glance card: the unique Wi-Fi count, and the unique Bluetooth one when the capture scans
/// it. The two stand side by side where the width is regular, unless the text is so large that the
/// Wi-Fi count would shrink to fit beside the other.
struct CountsCard: View {
  let wifi: UInt64
  /// Nil in a capture that scans Wi-Fi alone, so no zero stands for a scan nobody asked for.
  let bluetooth: UInt64?
  /// The unique Wi-Fi count by band, drawn under it. The summary lists these as rows instead.
  var bands: WifiBandTotals?

  @Environment(\.horizontalSizeClass) private var sizeClass
  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    let layout =
      sizeClass == .regular && !typeSize.isAccessibilitySize
      ? AnyLayout(HStackLayout(alignment: .top, spacing: 24))
      : AnyLayout(VStackLayout(alignment: .leading, spacing: 12))
    layout {
      VStack(alignment: .leading, spacing: 10) {
        BigCount(value: wifi, caption: Text("unique APs"), radio: .wifi)
        if let bands {
          BandShares(shares: BandShare.shares(of: bands))
          BandTotals(bands: bands)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      if let bluetooth {
        BigCount(
          value: bluetooth, caption: Text("unique BLE"), radio: .bluetooth, token: .glanceSecond)
      }
    }
    .padding(Layout.cardPadding)
    .glassCard(.countsCard)
  }
}

/// The unique Wi-Fi count of each band, in one row, or under each other where the text is too large
/// for that.
private struct BandTotals: View {
  let bands: WifiBandTotals

  var body: some View {
    ViewThatFits(in: .horizontal) {
      HStack(spacing: 16) { totals }
      VStack(alignment: .leading, spacing: 4) { totals }
    }
    .monospacedDigit()
  }

  @ViewBuilder private var totals: some View {
    Text("2.4 GHz \(UniqueCount.text(bands.ghz24))")
      .accessibilityLabel("2.4 GHz \(UniqueCount.spoken(bands.ghz24))")
    Text("5 GHz \(UniqueCount.text(bands.ghz5))")
      .accessibilityLabel("5 GHz \(UniqueCount.spoken(bands.ghz5))")
    Text("6 GHz \(UniqueCount.text(bands.ghz6))")
      .accessibilityLabel("6 GHz \(UniqueCount.spoken(bands.ghz6))")
  }
}
