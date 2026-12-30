import SwiftUI

/// The app's one screen: its tabs once the settings open, or why they did not.
struct RootView: View {
  let gate: SettingsGate

  var body: some View {
    Group {
      switch gate.state {
      case .opening:
        Color.clear.screenGround()
      case .open(let store):
        Shell(store: store).task { await store.follow() }
      case .refused(let error):
        SettingsRefusedScreen(error: error, resetFailed: gate.resetFailed) { await gate.reset() }
      }
    }
    .task { await gate.open() }
  }
}
