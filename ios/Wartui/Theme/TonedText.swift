import SwiftUI
import WartuiCore

// The only file in `Theme/` that imports the binding, so a target without it, such as a widget,
// can take the rest of the folder.

nonisolated extension Tone {
  /// The color a line in this tone wears.
  var color: Color {
    switch self {
    case .text: .text
    case .hint: .textSecondary
    case .ok: .ok
    case .warning: .warning
    case .fault: .fault
    }
  }
}

/// A line the app core worded, in its tone.
struct TonedText: View {
  let line: TextLine

  init(_ line: TextLine) {
    self.line = line
  }

  var body: some View {
    Text(verbatim: line.text)
      .themeFont(.body)
      .foregroundStyle(line.tone.color)
  }
}

#Preview {
  VStack(alignment: .leading) {
    TonedText(TextLine(text: "N10 was deaf on 48; recalibrated", tone: .warning))
    TonedText(TextLine(text: "14 of 14 ok", tone: .ok))
  }
  .screenGround()
}
