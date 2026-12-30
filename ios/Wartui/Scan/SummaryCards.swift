import SwiftUI
import WartuiCore

/// A line of the summary: what it is, and its value.
nonisolated struct SummaryRow: Equatable, Sendable {
  let label: String
  let value: String
  /// The value for VoiceOver, where it reads otherwise than it is written.
  var spoken: String?
  var tone = Tone.text

  /// The rows of a stopped capture, in order. A capture that scanned Wi-Fi alone has no Bluetooth
  /// row.
  static func rows(of summary: SummaryModel) -> [SummaryRow] {
    let bands = summary.uniqueWifiByBand
    var rows = [
      SummaryRow(String(localized: "2.4 GHz"), unique: bands.ghz24),
      SummaryRow(String(localized: "5 GHz"), unique: bands.ghz5),
      SummaryRow(String(localized: "6 GHz"), unique: bands.ghz6),
      SummaryRow(label: String(localized: "time"), value: ScanText.clock(summary.elapsedS)),
      SummaryRow(String(localized: "Wi-Fi sightings"), exact: summary.wifiSightings),
    ]
    if let bluetooth = summary.bluetooth {
      rows.append(SummaryRow(String(localized: "BLE sightings"), exact: bluetooth.sightings))
    }
    rows += summary.sources.map { source in
      SummaryRow(label: source.name, value: source.line.text, tone: source.line.tone)
    }
    return rows + [
      SummaryRow(label: String(localized: "file"), value: summary.file),
      SummaryRow(String(localized: "rows written"), exact: summary.written),
      SummaryRow(String(localized: "rows dropped"), exact: summary.dropped),
    ]
  }
}

nonisolated extension SummaryRow {
  private init(_ label: String, unique count: UInt64) {
    self.init(
      label: label, value: UniqueCount.text(count), spoken: UniqueCount.spoken(count))
  }

  private init(_ label: String, exact count: UInt64) {
    self.init(label: label, value: count.formatted())
  }
}

/// A stopped capture: why it stopped itself, if it did, the unique counts, and the rest in rows.
struct SummaryCards: View {
  let summary: SummaryModel

  var body: some View {
    if let reason = summary.reason { TonedText(reason) }
    CountsCard(wifi: summary.uniqueWifi, bluetooth: summary.bluetooth?.unique)
    VStack(spacing: 8) {
      ForEach(SummaryRow.rows(of: summary), id: \.label) { row in
        LabeledContent {
          Text(verbatim: row.value)
            .monospacedDigit()
            .foregroundStyle(row.tone.color)
            .multilineTextAlignment(.trailing)
            .accessibilityLabel(Text(verbatim: row.spoken ?? row.value))
        } label: {
          Text(verbatim: row.label).foregroundStyle(.textSecondary)
        }
      }
    }
    .padding(Layout.cardPadding)
    .glassCard()
  }
}
