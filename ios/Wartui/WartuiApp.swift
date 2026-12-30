import SwiftUI

@main
struct WartuiApp: App {
  /// It touches no file and no setting until the root view opens it, which a fixture never does.
  @State private var gate: SettingsGate

  init() {
    let log = SystemLog()
    _gate = State(initialValue: SettingsGate(launch: BindingLaunch.requested(log: log), log: log))
  }

  var body: some Scene {
    WindowGroup {
      root
        .preferredColorScheme(.dark)
        .tint(.wifi)
        .fontDesign(.monospaced)
    }
  }

  @ViewBuilder private var root: some View {
    #if DEBUG
      GalleryRoot { RootView(gate: gate) }
    #else
      RootView(gate: gate)
    #endif
  }
}
