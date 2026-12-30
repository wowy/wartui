import SwiftUI

/// The app's one screen: its tabs, once the core has started.
struct RootView: View {
  let gate: SettingsGate

  var body: some View {
    Group {
      switch gate.state {
      case .opening:
        Color.clear.screenGround()
      case .open(let store):
        Shell(store: store).task { await store.follow() }
      }
    }
    .task { await gate.open() }
  }
}
