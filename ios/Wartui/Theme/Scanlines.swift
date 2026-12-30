import SwiftUI

/// When the CRT's effects show. A piece reads the same without them.
nonisolated enum CRTEffect {
  /// Whether a shader effect is drawn.
  static func isShown(reduceMotion: Bool, increaseContrast: Bool, lowPower: Bool) -> Bool {
    !reduceMotion && !increaseContrast && !lowPower
  }

  /// Whether a glow is drawn. It is a still shadow, so motion and power do not count, but it
  /// blurs an edge that Increase Contrast asks for.
  static func glows(increaseContrast: Bool) -> Bool {
    !increaseContrast
  }
}

/// The scanline shader's values, in points.
nonisolated enum Scanlines {
  static let spacing: CGFloat = 4
  static let thickness: CGFloat = 1
  /// How much black a line mixes in. The `scanline` color is black at this opacity.
  static let strength = 0.19
}

private struct ScanlinesEffect: ViewModifier {
  let strength: Double

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.colorSchemeContrast) private var contrast
  @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled

  func body(content: Content) -> some View {
    content
      .colorEffect(
        ShaderLibrary.scanlines(
          .float(Scanlines.spacing), .float(Scanlines.thickness), .float(strength)),
        isEnabled: CRTEffect.isShown(
          reduceMotion: reduceMotion,
          increaseContrast: contrast == .increased,
          lowPower: lowPower)
      )
      .task {
        let changes = NotificationCenter.default.notifications(
          named: .NSProcessInfoPowerStateDidChange)
        // Read once the changes are observed, so none falls between the two.
        lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        for await _ in changes {
          lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        }
      }
  }
}

private struct Glow: ViewModifier {
  let color: Color
  let radius: CGFloat

  @Environment(\.colorSchemeContrast) private var contrast

  func body(content: Content) -> some View {
    let glows = CRTEffect.glows(increaseContrast: contrast == .increased)
    content.shadow(color: glows ? color : .clear, radius: glows ? radius : 0)
  }
}

extension View {
  /// Draws a CRT's scanlines over the view. Text under them stays text.
  func scanlines(strength: Double = Scanlines.strength) -> some View {
    modifier(ScanlinesEffect(strength: strength))
  }

  /// Makes the view glow in `color`.
  func glow(_ color: Color, radius: CGFloat) -> some View {
    modifier(Glow(color: color, radius: radius))
  }
}
