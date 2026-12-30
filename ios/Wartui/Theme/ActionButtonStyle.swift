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
      .themeFont(.button)
      .controlSize(.extraLarge)
      .buttonBorderShape(.capsule)
      .buttonSizing(.flexible)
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

#Preview {
  VStack(spacing: 12) {
    Button("START") {}.buttonStyle(.action(.start))
    Button("STOP") {}.buttonStyle(.action(.stop))
    Button("STOP") {}.buttonStyle(.action(.stop)).disabled(true)
  }
  .padding()
  .screenGround()
}
