import SwiftUI

/// What every screen sits on: the ground color, with an aura glowing behind the screen's top for
/// the cards' glass to pick up.
///
/// Where columns stand side by side, each draws its own part of the one ground (`GroundSpan`).
struct Ground: View {
  @Environment(\.horizontalSizeClass) private var sizeClass
  @Environment(\.groundSpan) private var span

  var body: some View {
    GeometryReader { geometry in
      let own = geometry.frame(in: .global)
      let whole = span?.frame ?? own
      ZStack {
        Color.ground
        RadialGradient(
          colors: [.auraInner, .auraOuter, .clear],
          center: UnitPoint(
            x: (whole.midX - own.minX) / max(own.width, 1),
            y: (whole.minY + whole.height * 0.05 - own.minY) / max(own.height, 1)),
          startRadius: 0,
          endRadius: (span?.sizeClass ?? sizeClass) == .regular ? 560 : 380)
      }
    }
    .ignoresSafeArea()
    .accessibilityHidden(true)
  }
}

/// The ground that the columns of a split view share: where it lies in the window, and its width.
nonisolated struct GroundSpan: Equatable, Sendable {
  let frame: CGRect
  let sizeClass: UserInterfaceSizeClass?
}

extension EnvironmentValues {
  /// Nil where a screen's ground is its own.
  @Entry var groundSpan: GroundSpan?
}

private struct SharedGround: ViewModifier {
  @Environment(\.horizontalSizeClass) private var sizeClass
  @State private var frame: CGRect?

  func body(content: Content) -> some View {
    content
      .environment(\.groundSpan, frame.map { GroundSpan(frame: $0, sizeClass: sizeClass) })
      .background {
        Ground()
          .onGeometryChange(for: CGRect.self) {
            $0.frame(in: .global)
          } action: {
            frame = $0
          }
          .ignoresSafeArea()
      }
  }
}

extension View {
  /// Fills the screen and puts the ground behind it.
  func screenGround() -> some View {
    frame(maxWidth: .infinity, maxHeight: .infinity)
      .background { Ground() }
  }

  /// Puts one ground behind a split view. Each column covers it with its own background, so the
  /// columns' `screenGround` draw the same ground, in step.
  func sharedGround() -> some View { modifier(SharedGround()) }
}

#Preview {
  Ground()
}
