import UIKit

/// Whether the operator has the app in front of them, which iOS wants before it shows the picker.
nonisolated protocol SceneActivity: Sendable {
  /// Returns once one of the app's scenes is active in the foreground.
  func waitUntilActive() async
}

/// The app's connected scenes.
nonisolated struct ConnectedScenes: SceneActivity {
  private let center: NotificationCenter
  private let hasActive: @MainActor @Sendable () -> Bool

  init(
    center: NotificationCenter = .default,
    hasActive: @escaping @MainActor @Sendable () -> Bool = {
      UIApplication.shared.connectedScenes.contains { $0.activationState == .foregroundActive }
    }
  ) {
    self.center = center
    self.hasActive = hasActive
  }

  /// It listens before it looks, so a scene that turns active between the two ends the wait.
  @MainActor func waitUntilActive() async {
    let activations = AsyncStream.makeStream(of: Void.self)
    let observer = center.addObserver(
      forName: UIScene.didActivateNotification, object: nil, queue: nil
    ) { _ in
      activations.continuation.yield()
    }
    defer { center.removeObserver(observer) }
    if hasActive() { return }
    for await _ in activations.stream { return }
  }
}
