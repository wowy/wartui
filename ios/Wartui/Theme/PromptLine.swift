import SwiftUI

/// A screen's heading: a prompt mark, the headline and a block cursor.
///
/// VoiceOver reads it as one heading, the headline alone.
struct PromptLine: View {
  let headline: Text

  init(_ headline: Text) {
    self.headline = headline
  }

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: 2) {
      Text("\(Text(verbatim: "> ").foregroundStyle(.wifi))\(headline)")
        .foregroundStyle(.text)
      Cursor()
    }
    .themeFont(.title)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(headline)
    .accessibilityAddTraits(.isHeader)
  }
}

/// The block cursor, a character of the line it ends. It blinks, and stands steady under Reduce
/// Motion.
///
/// A timeline and not an animation: a terminal's cursor is lit or not, with no fade between, and a
/// timeline draws twice a cycle where an animation draws every frame for as long as it shows.
private struct Cursor: View {
  /// How long the cursor stays lit, and then unlit.
  private static let beat = 0.6

  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let block = Text(verbatim: "\u{2588}").foregroundStyle(.wifi)
    if reduceMotion {
      block
    } else {
      TimelineView(.periodic(from: .distantPast, by: Self.beat)) { timeline in
        block.opacity(Self.isLit(at: timeline.date) ? 1 : 0)
      }
    }
  }

  private static func isLit(at date: Date) -> Bool {
    let beats = date.timeIntervalSince(.distantPast) / beat
    return Int(beats.rounded()).isMultiple(of: 2)
  }
}

#Preview {
  PromptLine(Text(verbatim: "scan wifi + bt"))
    .screenGround()
}
