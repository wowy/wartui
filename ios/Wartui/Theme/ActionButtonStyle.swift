import SwiftUI

/// The START and STOP buttons: the system's prominent glass, tinted, in a full-width capsule.
///
/// It composes the system's style and draws nothing, so the button keeps its label, trait, action,
/// and its pointer and keyboard behavior.
struct ActionButtonStyle: PrimitiveButtonStyle {
  enum Action {
    case start
    case stop
  }

  let action: Action

  func makeBody(configuration: Configuration) -> some View {
    Button(configuration)
      .buttonStyle(.glassProminent)
      .tint(tint)
      // The system's own label is white, which neither tint is dark enough for.
      .foregroundStyle(.ground)
      .actionSize()
  }

  private var tint: Color {
    switch action {
    case .start: .wifi
    case .stop: .stop
    }
  }
}

extension PrimitiveButtonStyle where Self == ActionButtonStyle {
  static func action(_ action: ActionButtonStyle.Action) -> ActionButtonStyle {
    ActionButtonStyle(action: action)
  }
}

/// A screen's lesser button, such as OPEN SCAN: the system's plain glass, as wide and tall as START.
///
/// It composes the system's style as `ActionButtonStyle` does.
struct SecondaryActionButtonStyle: PrimitiveButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    Button(configuration)
      .buttonStyle(.glass)
      .modifier(SecondaryLabelColor())
      .actionSize()
  }
}

/// Dims the label of a button that takes no tap: plain glass looks the same either way.
private struct SecondaryLabelColor: ViewModifier {
  @Environment(\.isEnabled) private var isEnabled

  func body(content: Content) -> some View {
    content.foregroundStyle(isEnabled ? .text : .textTertiary)
  }
}

extension PrimitiveButtonStyle where Self == SecondaryActionButtonStyle {
  static var secondaryAction: SecondaryActionButtonStyle { SecondaryActionButtonStyle() }
}

extension View {
  /// The type and the shape the two styles share: a full-width capsule.
  fileprivate func actionSize() -> some View {
    themeFont(.button)
      .controlSize(.extraLarge)
      .buttonBorderShape(.capsule)
      .buttonSizing(.flexible)
  }
}

#Preview {
  VStack(spacing: 12) {
    Button("START") {}.buttonStyle(.action(.start))
    Button("STOP") {}.buttonStyle(.action(.stop))
    Button("STOP") {}.buttonStyle(.action(.stop)).disabled(true)
    Button("OPEN SCAN") {}.buttonStyle(.secondaryAction)
    Button("OPEN SCAN") {}.buttonStyle(.secondaryAction).disabled(true)
  }
  .padding()
  .screenGround()
}
