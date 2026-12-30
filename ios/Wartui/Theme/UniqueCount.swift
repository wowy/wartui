import Foundation

/// How a unique count is written. It is an estimate, so it reads "about": `~1,204`.
///
/// A count of sightings or rows is exact and carries no `~`.
nonisolated enum UniqueCount {
  static func text(_ count: UInt64) -> String {
    String(localized: "~\(count.formatted())")
  }

  /// The same for VoiceOver, which would read the mark as a character.
  static func spoken(_ count: UInt64) -> String {
    String(localized: "about \(count.formatted())")
  }
}
