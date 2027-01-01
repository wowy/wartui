import SwiftUI

/// What every screen sits on: the ground color, with an aura glowing behind the screen's top for
/// the cards' glass to pick up.
struct Ground: View {
  @Environment(\.horizontalSizeClass) private var sizeClass

  var body: some View {
    ZStack {
      Color.ground
      RadialGradient(
        colors: [.auraInner, .auraOuter, .clear],
        center: UnitPoint(x: 0.5, y: 0.05),
        startRadius: 0,
        endRadius: sizeClass == .regular ? 560 : 380)
    }
    .ignoresSafeArea()
    .accessibilityHidden(true)
  }
}

extension View {
  /// Fills the screen and puts the ground behind it.
  func screenGround() -> some View {
    frame(maxWidth: .infinity, maxHeight: .infinity)
      .background { Ground() }
  }
}

#Preview {
  Ground()
}
