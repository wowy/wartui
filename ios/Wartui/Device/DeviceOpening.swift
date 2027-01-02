/// What the Device tab opens with, for a fixture. The app opens with nothing open.
nonisolated struct DeviceOpening: Equatable, Sendable {
  /// The receiver's satellites.
  var isSkyOpen = false
  /// The node in this slot.
  var node: UInt8?
  /// The device's settings.
  var hasSettingsOpen = false
  /// The question FORGET ALL PAIRINGS asks, over the settings.
  var isForgetAsked = false
}
