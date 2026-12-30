import SwiftUI

/// A card: the system's glass in a rounded rectangle. The glass draws its own edge, blur and
/// highlights.
private struct GlassCard: ViewModifier {
  let shape: CardShape
  let tint: Color?

  @Environment(\.horizontalSizeClass) private var sizeClass

  func body(content: Content) -> some View {
    content.glassEffect(
      .regular.tint(tint),
      in: RoundedRectangle(cornerRadius: shape.radius(for: sizeClass), style: .continuous))
  }
}

extension View {
  /// Puts the view on a glass card. Cards that share a screen sit in one `GlassEffectContainer`,
  /// since glass cannot sample other glass.
  func glassCard(_ shape: CardShape = .card, tint: Color? = nil) -> some View {
    modifier(GlassCard(shape: shape, tint: tint))
  }
}

#Preview {
  GlassEffectContainer {
    VStack(spacing: 12) {
      ForEach(CardShape.allCases, id: \.self) { shape in
        Text(verbatim: shape.rawValue)
          .padding(Layout.cardPadding)
          .frame(maxWidth: .infinity)
          .glassCard(shape)
      }
      Text(verbatim: "tinted")
        .padding(Layout.cardPadding)
        .glassCard(tint: .fault.opacity(0.3))
    }
  }
  .padding()
  .themeFont(.body)
  .foregroundStyle(.text)
  .screenGround()
}
