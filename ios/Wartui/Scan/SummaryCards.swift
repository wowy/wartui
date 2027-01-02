import SwiftUI
import WartuiCore

nonisolated extension ValueRow {
  /// The rows of a stopped capture, in order. A capture that scanned Wi-Fi alone has no Bluetooth
  /// row.
  static func rows(of summary: SummaryModel) -> [ValueRow] {
    var rows = BandTotal.drawn(from: summary.uniqueWifiByBand).map { band in
      ValueRow(band.name, unique: band.unique)
    }
    rows += [
      ValueRow(label: String(localized: "time"), value: ScanText.clock(summary.elapsedS)),
      ValueRow(String(localized: "Wi-Fi sightings"), exact: summary.wifiSightings),
    ]
    if let bluetooth = summary.bluetooth {
      rows.append(ValueRow(String(localized: "BLE sightings"), exact: bluetooth.sightings))
    }
    rows += summary.sources.map { source in
      ValueRow(label: source.name, value: source.line.text, tone: source.line.tone)
    }
    return rows + [
      ValueRow(label: String(localized: "file"), value: summary.file),
      ValueRow(String(localized: "rows written"), exact: summary.written),
      ValueRow(String(localized: "rows dropped"), exact: summary.dropped),
    ]
  }

  private init(_ label: String, unique count: UInt64) {
    self.init(label: label, value: UniqueCount.text(count), spoken: UniqueCount.spoken(count))
  }
}

/// A stopped capture: why it stopped itself, if it did, the unique counts, and the rest in rows.
struct SummaryCards: View {
  let summary: SummaryModel

  var body: some View {
    if let reason = summary.reason { TonedText(reason) }
    CountsCard(wifi: summary.uniqueWifi, bluetooth: summary.bluetooth?.unique)
    ValueRows(rows: ValueRow.rows(of: summary))
      .padding(Layout.cardPadding)
      .glassCard()
  }
}
