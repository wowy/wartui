import SwiftUI

@main
struct WartuiApp: App {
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
      GalleryRoot()
    #else
      Placeholder()
    #endif
  }
}

/// What the app shows until it has its screens.
struct Placeholder: View {
  var body: some View {
    PromptLine(Text(verbatim: "wartui"))
      .screenGround()
  }
}

#Preview {
  Placeholder()
}
