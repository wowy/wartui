import SwiftUI
import Testing
import WartuiCore

@testable import Wartui

struct ThemeTests {
  @Test(arguments: [
    (false, false, false, true),
    (true, false, false, false),
    (false, true, false, false),
    (false, false, true, false),
    (true, true, false, false),
    (true, false, true, false),
    (false, true, true, false),
    (true, true, true, false),
  ])
  func `shader effect shows only when no setting asks for less`(
    reduceMotion: Bool, increaseContrast: Bool, lowPower: Bool, isShown: Bool
  ) {
    #expect(
      CRTEffect.isShown(
        reduceMotion: reduceMotion, increaseContrast: increaseContrast, lowPower: lowPower)
        == isShown)
  }

  @Test func `glow is off when contrast is increased`() {
    #expect(CRTEffect.glows(increaseContrast: false))
    #expect(!CRTEffect.glows(increaseContrast: true))
  }

  @Test(arguments: [
    (Tone.text, Color.text),
    (.hint, .textSecondary),
    (.ok, .ok),
    (.warning, .warning),
    (.fault, .fault),
  ])
  func `tone wears its token`(tone: Tone, color: Color) {
    #expect(tone.color == color)
  }

  @Test(arguments: [
    (TypeToken.glance, CGFloat(80), CGFloat(100)),
    (.glanceSecond, 36, 64),
    (.title, 20, 26),
    (.button, 17, 18),
    (.body, 12, 13),
    (.label, 11, 12),
  ])
  func `type token takes its size from the width`(
    token: TypeToken, compact: CGFloat, regular: CGFloat
  ) {
    #expect(token.size(for: .compact) == compact)
    #expect(token.size(for: .regular) == regular)
    #expect(token.size(for: nil) == compact)
  }

  @Test func `type tokens are never under eleven points`() {
    #expect(TypeToken.allCases.allSatisfy { $0.size(for: .compact) >= 11 })
  }
}
