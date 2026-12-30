import SwiftUI

/// A screen's heading: a prompt mark, the headline and a block cursor.
///
/// VoiceOver reads it as one heading, the headline alone.
struct PromptLine: View {
  let headline: Text
  let color: Color

  /// `color` is the headline's. The prompt mark and the cursor keep theirs.
  init(_ headline: Text, color: Color = .text) {
    self.headline = headline
    self.color = color
  }

  var body: some View {
    // The mark stands apart, so a headline that wraps starts each line under its first word.
    HStack(alignment: .firstTextBaseline, spacing: 0) {
      Text(verbatim: "> ").foregroundStyle(.wifi)
      CursorLine(headline: headline.foregroundStyle(color))
    }
    .themeFont(.title)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(headline)
    .accessibilityAddTraits(.isHeader)
  }
}

/// The headline and the block cursor, one text, so the cursor follows the last word wherever the
/// line wraps. It blinks, and stands steady under Reduce Motion.
///
/// A timeline and not an animation: a terminal's cursor is lit or not, with no fade between, and a
/// timeline draws twice a cycle where an animation draws every frame for as long as it shows.
private struct CursorLine: View {
  /// How long the cursor stays lit, and then unlit.
  private static let beat = 0.6

  let headline: Text

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    if reduceMotion {
      line(isLit: true)
    } else {
      TimelineView(.periodic(from: .distantPast, by: Self.beat)) { timeline in
        line(isLit: Self.isLit(at: timeline.date))
      }
    }
  }

  /// An unlit cursor is clear and not left out, so the line wraps the same either way.
  private func line(isLit: Bool) -> Text {
    Text("\(headline)\(Text(verbatim: "\u{2588}").foregroundStyle(isLit ? .wifi : .clear))")
  }

  private static func isLit(at date: Date) -> Bool {
    let beats = date.timeIntervalSince(.distantPast) / beat
    return Int(beats.rounded()).isMultiple(of: 2)
  }
}

#Preview {
  VStack(alignment: .leading) {
    PromptLine(Text(verbatim: "scan wifi + bt"))
    PromptLine(Text(verbatim: "no device"), color: .textSecondary)
    PromptLine(Text(verbatim: "waiting for a fix before the scan starts"), color: .warning)
  }
  .screenGround()
}
