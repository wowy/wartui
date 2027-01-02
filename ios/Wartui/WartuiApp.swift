import SwiftUI
import UIKit
import WartuiCore

@main
struct WartuiApp: App {
  /// It touches no file and no setting until the root view opens it, which a fixture never does.
  @State private var gate: SettingsGate
  private let form = HostForm(idiom: UIDevice.current.userInterfaceIdiom)

  init() {
    let log = SystemLog()
    let launch = BindingLaunch.requested(form: form, log: log)
    _gate = State(initialValue: SettingsGate(launch: launch, log: log))
  }

  var body: some Scene {
    WindowGroup {
      root
        .preferredColorScheme(.dark)
        .tint(.wifi)
        .fontDesign(.monospaced)
        .environment(\.hostForm, form)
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
