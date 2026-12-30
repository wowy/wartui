import SwiftUI

/// A glance value: a unique count large enough to read from a car's seat, in its radio's color,
/// over its caption.
///
/// The number is text under the CRT's effects, so VoiceOver reads it, as the caption's value, and
/// Dynamic Type sizes it.
struct BigCount: View {
  /// The radio a count is of, which picks its color.
  enum Radio {
    case wifi
    case bluetooth

    var color: Color {
      switch self {
      case .wifi: .wifi
      case .bluetooth: .bluetooth
      }
    }
  }

  let value: UInt64
  let caption: Text
  let radio: Radio
  var token = TypeToken.glance

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      Text(verbatim: UniqueCount.text(value))
        .monospacedDigit()
        .contentTransition(.numericText())
        .lineLimit(1)
        // Five digits shrink a little on a 375 pt phone, and six more. A smaller count is
        // readable, and one cut short is wrong.
        .themeFont(token, minimumScale: 0.6)
        .foregroundStyle(radio.color)
        .scanlines()
        .glow(radio.color.opacity(0.45), radius: 24)
      caption
        .themeFont(.body)
        .foregroundStyle(.textSecondary)
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(caption)
    .accessibilityValue(Text(verbatim: UniqueCount.spoken(value)))
  }
}

#Preview {
  VStack(alignment: .leading, spacing: 20) {
    BigCount(value: 1204, caption: Text("unique APs"), radio: .wifi)
    BigCount(
      value: 318, caption: Text("unique BLE"), radio: .bluetooth, token: .glanceSecond)
  }
  .screenGround()
}
