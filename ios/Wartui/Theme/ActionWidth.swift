import SwiftUI

/// How wide a button is: all the width where that is compact, and `Layout.actionWidth` where it is
/// regular, which grows with the text in it.
private struct ActionWidth: ViewModifier {
  @Environment(\.horizontalSizeClass) private var sizeClass
  @ScaledMetric(relativeTo: .headline) private var width = Layout.actionWidth

  func body(content: Content) -> some View {
    content.frame(maxWidth: sizeClass == .regular ? width : .infinity)
  }
}

extension View {
  /// Sizes a button under a screen's content.
  func actionWidth() -> some View { modifier(ActionWidth()) }

  /// Sizes a card's own button, and stands it at the card's trailing edge.
  func cardAction() -> some View {
    actionWidth().frame(maxWidth: .infinity, alignment: .trailing)
  }
}
