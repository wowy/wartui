import SwiftUI
import WartuiCore

/// A line of a card that lists values: what it is, and its value.
nonisolated struct ValueRow: Equatable, Sendable {
  let label: String
  let value: String
  /// The value for VoiceOver, where it reads otherwise than it is written.
  var spoken: String?
  var tone = Tone.text
}

nonisolated extension ValueRow {
  init(_ label: String, exact count: UInt64) {
    self.init(label: label, value: count.formatted())
  }

  init(_ label: String, _ line: TextLine) {
    self.init(label: label, value: line.text, tone: line.tone)
  }
}

/// A card's rows. No two have the same label.
struct ValueRows: View {
  let rows: [ValueRow]

  var body: some View {
    VStack(spacing: 8) {
      ForEach(rows, id: \.label) { row in
        LabeledContent {
          Text(verbatim: row.value)
            .monospacedDigit()
            .foregroundStyle(row.tone.color)
        } label: {
          Text(verbatim: row.label).foregroundStyle(.textSecondary)
        }
        // One stop for VoiceOver, which reads the label and then the value.
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: row.label))
        .accessibilityValue(Text(verbatim: row.spoken ?? row.value))
      }
    }
    .labeledContentStyle(.valueRow)
  }
}

/// The label and its value at the two ends of a line, or the value under its label where a line is
/// too short for both, as a large text size makes it.
struct ValueRowStyle: LabeledContentStyle {
  func makeBody(configuration: Configuration) -> some View {
    ViewThatFits(in: .horizontal) {
      HStack(alignment: .firstTextBaseline, spacing: 16) {
        configuration.label
        Spacer(minLength: 0)
        configuration.content
      }
      VStack(alignment: .leading, spacing: 0) {
        configuration.label
        configuration.content
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
  }
}

extension LabeledContentStyle where Self == ValueRowStyle {
  static var valueRow: ValueRowStyle { ValueRowStyle() }
}

#Preview {
  ValueRows(rows: [
    ValueRow("status", TextLine(text: "stale", tone: .warning)),
    ValueRow("sightings", exact: 48_912),
  ])
  .padding()
  .themeFont(.body)
  .screenGround()
}
