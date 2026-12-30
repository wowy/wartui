import SwiftUI
import WartuiCore

/// The five tabs. iPadOS shows them as a bar on top that opens into a sidebar.
struct Shell: View {
  let store: AppStore
  @State private var selected: AppTab

  /// Opens on `tab`, or on the one the model calls for. It is read once: a later model moves nobody
  /// off the tab they are on.
  init(store: AppStore, opening tab: AppTab? = nil) {
    self.store = store
    _selected = State(initialValue: tab ?? .first(for: store.model))
  }

  var body: some View {
    TabView(selection: $selected) {
      ForEach(AppTab.allCases, id: \.self) { tab in
        Tab(tab.title, systemImage: tab.symbol, value: tab) { screen(for: tab) }
      }
    }
    .tabViewStyle(.sidebarAdaptable)
  }

  @ViewBuilder private func screen(for tab: AppTab) -> some View {
    let link = store.model.link.line
    switch tab {
    case .device:
      DeviceTab(stage: store.model.stage, link: link, device: store.model.device) {
        store.send(.device($0))
      }
    case .scan:
      ScanTab(stage: store.model.stage, scan: store.model.scan) { store.send(.scan($0)) }
    case .map:
      TabScreen(link) { MapTab() }
    case .captures:
      TabScreen(link) {
        CapturesTab(
          captures: store.model.captures,
          refresh: { store.send(.captures(.refresh)) },
          openScan: { selected = .scan })
      }
    case .settings:
      TabScreen(link) {
        SettingsTab(settings: store.model.settings, build: .current) { store.send(.settings($0)) }
      }
    }
  }
}

/// The frame of a tab with no buttons of its own: the ground, the core's line as the prompt, and the
/// screen's margins. `ActionScreen` is the other tabs'.
private struct TabScreen<Content: View>: View {
  let line: TextLine
  let content: Content

  @Environment(\.horizontalSizeClass) private var sizeClass

  init(_ line: TextLine, @ViewBuilder content: () -> Content) {
    self.line = line
    self.content = content()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: Layout.cardGap(for: sizeClass)) {
      PromptLine(Text(verbatim: line.text), color: line.tone.color)
      content
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    .padding(.horizontal, Layout.screenMargin(for: sizeClass))
    .themeFont(.body)
    .foregroundStyle(.text)
    .screenGround()
  }
}

#if DEBUG
  #Preview {
    Shell(store: AppStore(core: FakeAppCore(SampleModel.noDevice)))
      .preferredColorScheme(.dark)
      .tint(.wifi)
  }
#endif
