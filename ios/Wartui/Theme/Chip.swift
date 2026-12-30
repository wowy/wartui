import SwiftUI

extension View {
  /// Puts a short `Text` or `Label` on a small glass capsule.
  func chip() -> some View {
    themeFont(.label)
      .foregroundStyle(.text)
      .padding(.horizontal, 12)
      .padding(.vertical, 6)
      .glassEffect(.regular, in: .capsule)
  }
}

#Preview {
  GlassEffectContainer {
    HStack {
      Text(verbatim: "00:42:17").chip()
      Label {
        Text(verbatim: "phone")
      } icon: {
        Image(systemName: "location")
      }
      .chip()
    }
  }
  .screenGround()
}
