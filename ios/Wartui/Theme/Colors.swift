import SwiftUI

/// The app's colors. The app is dark only, so each has one value.
///
/// They extend `ShapeStyle` as SwiftUI's own colors do, so a view writes `.foregroundStyle(.wifi)`
/// and `Color.wifi` names the same one.
nonisolated extension ShapeStyle where Self == Color {
  static var ground: Color { Color(hex: 0x05070C) }
  static var auraInner: Color { Color(hex: 0x1DD68A).opacity(0.22) }
  static var auraOuter: Color { Color(hex: 0x2A6CFF).opacity(0.08) }

  static var text: Color { Color(hex: 0xE6EDF3) }
  static var textSecondary: Color { Color(hex: 0x8B98A9) }
  static var textTertiary: Color { Color(hex: 0x5D6878) }

  /// Wi-Fi's color on every screen, and the app's tint, the prompt and the cursor.
  static var wifi: Color { Color(hex: 0x3DFFA2) }
  static var bluetooth: Color { Color(hex: 0x9AA8FF) }

  static var ok: Color { Color(hex: 0x3DFFA2) }
  static var warning: Color { Color(hex: 0xFFCC66) }
  static var fault: Color { Color(hex: 0xFF5F57) }
  static var stop: Color { Color(hex: 0xFF5F57) }

  static var hairline: Color { Color.white.opacity(0.12) }
  static var scanline: Color { Color.black.opacity(Scanlines.strength) }
}

nonisolated extension Color {
  /// An sRGB color from `0xRRGGBB`, so a token reads as it does in Sketch.
  fileprivate init(hex: UInt32) {
    self.init(
      red: Double(hex >> 16 & 0xFF) / 255,
      green: Double(hex >> 8 & 0xFF) / 255,
      blue: Double(hex & 0xFF) / 255)
  }
}
