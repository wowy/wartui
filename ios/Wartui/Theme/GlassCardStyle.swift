import SwiftUI

/// A card with a heading: a `GroupBox` on glass, its label as the heading where it has one.
///
/// A style draws the whole group, so the header trait VoiceOver's rotor moves by is set here.
struct GlassCardStyle: GroupBoxStyle {
  func makeBody(configuration: Configuration) -> some View {
    VStack(alignment: .leading, spacing: 12) {
      configuration.label.foregroundStyle(.textSecondary).accessibilityAddTraits(.isHeader)
      configuration.content
    }
    .padding(Layout.cardPadding)
    .frame(maxWidth: .infinity, alignment: .leading)
    .glassCard()
  }
}

extension GroupBoxStyle where Self == GlassCardStyle {
  static var glassCard: GlassCardStyle { GlassCardStyle() }
}

#Preview {
  GlassEffectContainer {
    VStack(spacing: 12) {
      GroupBox("about") {
        LabeledContent("version", value: "0.5.0")
        Button("START") {}.buttonStyle(.action(.start)).cardAction()
      }
      GroupBox { Text(verbatim: "a card with no heading") }
    }
  }
  .groupBoxStyle(.glassCard)
  .padding()
  .themeFont(.body)
  .foregroundStyle(.text)
  .screenGround()
}
