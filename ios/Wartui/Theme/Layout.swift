import SwiftUI

/// The spacing of a screen, by the width it has.
nonisolated enum Layout {
  /// Between a screen's edge and its content.
  static func screenMargin(for sizeClass: UserInterfaceSizeClass?) -> CGFloat {
    sizeClass == .regular ? 32 : 16
  }

  /// Between two cards.
  static func cardGap(for sizeClass: UserInterfaceSizeClass?) -> CGFloat {
    sizeClass == .regular ? 16 : 12
  }

  /// Between a card's edge and its content.
  static let cardPadding: CGFloat = 20

  /// The device's screen, where a node's card stands beside it. An iPad mini in portrait keeps as
  /// much for the card.
  static let deviceColumnWidth: CGFloat = 380

  /// A button's where the width is regular, at the default text size.
  static let actionWidth: CGFloat = 260
}

/// The kinds of card, each with its corner radius. Chips and the START and STOP buttons are
/// capsules.
nonisolated enum CardShape: String, CaseIterable, Sendable {
  /// The card that holds the glance values.
  case countsCard
  case card
  /// A card one line high.
  case lineCard

  func radius(for sizeClass: UserInterfaceSizeClass?) -> CGFloat {
    switch self {
    case .countsCard: sizeClass == .regular ? 28 : 26
    case .card: 22
    case .lineCard: 18
    }
  }
}
