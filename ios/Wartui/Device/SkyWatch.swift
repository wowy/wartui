import WartuiCore

/// Whether the receiver's satellites are in front of the operator, and what the core was last told.
///
/// The device's receiver sends its satellites only while the core is told they are on screen, so
/// every way off the screen has to tell it.
nonisolated struct SkyWatch: Equatable, Sendable {
  /// The operator opened the satellites. They stay open while the screen or the app is away.
  var isOpen: Bool
  /// The connected device's screen has appeared, and no node's page is over it. iOS says it
  /// appeared when it makes it behind another tab too, so this is not enough by itself.
  var isScreenShown = false
  /// What the core was last told. It starts at false.
  private var isShown = false

  init(isOpen: Bool = false) {
    self.isOpen = isOpen
  }

  /// What to tell the core now, or nil when it has been told already. `isTabInFront` is whether the
  /// Device tab is the one selected.
  mutating func report(
    isTabInFront: Bool, hasReceiver: Bool, isForeground: Bool
  ) -> DeviceIntent? {
    let shows = isOpen && isScreenShown && isTabInFront && hasReceiver && isForeground
    guard shows != isShown else { return nil }
    isShown = shows
    return .showSky(shows)
  }
}
