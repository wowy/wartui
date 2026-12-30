import SwiftUI

/// The app's type: SF Mono, through the system's monospaced design.
///
/// A token names a size at the default text size for each width, and the text style whose Dynamic
/// Type curve it follows. SwiftUI scales only a text style or a bundled font on its own, so
/// `ThemeFont` scales these with `ScaledMetric`.
nonisolated enum TypeToken: String, CaseIterable, Sendable {
  case glance
  case glanceSecond
  case title
  case button
  case body
  case label

  /// The size in points at the default text size. No size class yet reads as compact, the
  /// narrower.
  func size(for sizeClass: UserInterfaceSizeClass?) -> CGFloat {
    let isRegular = sizeClass == .regular
    return switch self {
    case .glance: isRegular ? 100 : 80
    case .glanceSecond: isRegular ? 64 : 36
    case .title: isRegular ? 26 : 20
    case .button: isRegular ? 18 : 17
    case .body: isRegular ? 13 : 12
    case .label: isRegular ? 12 : 11
    }
  }

  var weight: Font.Weight {
    switch self {
    case .glance, .glanceSecond: .medium
    case .title, .button: .semibold
    case .body, .label: .regular
    }
  }

  /// The text style the token grows and shrinks with.
  var textStyle: Font.TextStyle {
    switch self {
    case .glance: .largeTitle
    case .glanceSecond: .title
    case .title: .title3
    case .button: .headline
    case .body: .footnote
    case .label: .caption2
    }
  }
}

/// Sets a token's font for the width the view has.
private struct ThemeFont: ViewModifier {
  let token: TypeToken
  let minimumScale: CGFloat?

  @Environment(\.horizontalSizeClass) private var sizeClass
  // Two, because `ScaledMetric` takes its size before a view can read its size class.
  @ScaledMetric private var compact: CGFloat
  @ScaledMetric private var regular: CGFloat

  init(token: TypeToken, minimumScale: CGFloat?) {
    self.token = token
    self.minimumScale = minimumScale
    _compact = ScaledMetric(wrappedValue: token.size(for: .compact), relativeTo: token.textStyle)
    _regular = ScaledMetric(wrappedValue: token.size(for: .regular), relativeTo: token.textStyle)
  }

  func body(content: Content) -> some View {
    let size = sizeClass == .regular ? regular : compact
    content
      .font(.system(size: size, weight: token.weight, design: .monospaced))
      .minimumScaleFactor(shrink(from: size))
  }

  /// `minimumScale` is a share of the size at the default text size. A larger text size grows the
  /// text until it fills its line and then gives the growth back, rather than cutting it short.
  private func shrink(from size: CGFloat) -> CGFloat {
    guard let minimumScale else { return 1 }
    return min(1, minimumScale * token.size(for: sizeClass) / size)
  }
}

extension View {
  /// Sets the font to a token's. A line that has to fit its width names the least share of the
  /// token's size it may shrink to.
  func themeFont(_ token: TypeToken, minimumScale: CGFloat? = nil) -> some View {
    modifier(ThemeFont(token: token, minimumScale: minimumScale))
  }
}

#Preview {
  VStack(alignment: .leading, spacing: 12) {
    ForEach(TypeToken.allCases, id: \.self) { token in
      Text(verbatim: token.rawValue).themeFont(token)
    }
  }
  .foregroundStyle(.text)
  .screenGround()
}
