import WartuiCore

/// The app core as the rest of the app sees it: numbered models, and the operator's intents.
///
/// The binding's object needs the Rust library and opens real files, so the views and their store
/// hold this instead, and a test or a fixture hands them a fake.
nonisolated protocol AppCore: Sendable {
  /// The latest model, at once.
  func model() -> AppModelNumbered

  /// The newest model past `seq`, once there is one, or nil once the core has shut down.
  ///
  /// The binding does not hear a canceled task: its call returns at the next model. A caller
  /// checks for cancellation itself.
  func nextModel(after seq: UInt64) async -> AppModelNumbered?

  /// Hands the core an intent, and returns at once. It throws when the core has shut down.
  func send(_ intent: WartuiIntent) throws
}

/// The app core over the binding.
nonisolated struct BindingAppCore: AppCore {
  // Qualified, because the app's own type is called `WartuiApp` too.
  let app: WartuiCore.WartuiApp

  func model() -> AppModelNumbered { app.model() }

  func nextModel(after seq: UInt64) async -> AppModelNumbered? { await app.nextModel(after: seq) }

  func send(_ intent: WartuiIntent) throws { try app.send(intent: intent) }
}
