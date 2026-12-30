import SwiftUI
import WartuiCore

/// In place of the tabs when the settings do not open: what is wrong, and the reset.
///
/// It names no file, since the operator can reach none on the phone.
struct SettingsRefusedScreen: View {
  let error: SettingsError
  let resetFailed: Bool
  let reset: () async -> Void

  @State private var isConfirming = false
  @State private var isResetting = false
  @Environment(\.horizontalSizeClass) private var sizeClass

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: Layout.cardGap(for: sizeClass)) {
        Text(verbatim: "Wartui").themeFont(.title).foregroundStyle(.wifi)
        Text("The settings could not be opened")
          .themeFont(.title)
          .foregroundStyle(.fault)
          .accessibilityAddTraits(.isHeader)
        Text(verbatim: RefusalLine.line(for: error))
        Text(
          "Wartui does not run on defaults in their place: a capture would record the networks you excluded."
        )
        .foregroundStyle(.textSecondary)
        if resetFailed {
          Text("The settings could not be reset. Try again.").foregroundStyle(.fault)
        }
      }
      .padding(.vertical, Layout.cardGap(for: sizeClass))
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .safeAreaBar(edge: .bottom) { resetButton }
    .padding(.horizontal, Layout.screenMargin(for: sizeClass))
    .themeFont(.body)
    .foregroundStyle(.text)
    .screenGround()
    // The view owns the reset, which a button's action could only start in a task nobody owns.
    .task(id: isResetting) {
      guard isResetting else { return }
      await reset()
      isResetting = false
    }
  }

  private var resetButton: some View {
    Button("RESET SETTINGS") { isConfirming = true }
      .buttonStyle(.action(.stop))
      .disabled(isResetting)
      // An alert and not a confirmation dialog, which drops its cancel button where it is a popover.
      .alert("Reset the settings?", isPresented: $isConfirming) {
        Button("yes", role: .destructive) { isResetting = true }
        Button("no", role: .cancel) {}
      } message: {
        Text("The stored API keys are cleared, and Wartui starts with the default settings.")
      }
  }
}

#Preview {
  SettingsRefusedScreen(
    error: .Malformed(place: "wartui.toml", detail: "line 4, column 9"), resetFailed: true
  ) {}
  .preferredColorScheme(.dark)
}
