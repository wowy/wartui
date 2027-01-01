import SwiftUI
import WartuiCore

/// The five tabs. iPadOS shows them as a bar on top that opens into a sidebar.
struct Shell: View {
  let store: AppStore
  let device: DeviceOpening
  @State private var selected: AppTab

  /// Opens on `tab`, or on the one the model calls for. It is read once: a later model moves nobody
  /// off the tab they are on. `device` is what the Device tab opens with.
  init(store: AppStore, opening tab: AppTab? = nil, device: DeviceOpening = DeviceOpening()) {
    self.store = store
    self.device = device
    _selected = State(initialValue: tab ?? .first(for: store.model))
  }

  var body: some View {
    TabView(selection: $selected) {
      ForEach(AppTab.allCases, id: \.self) { tab in
        Tab(tab.title, systemImage: tab.symbol, value: tab) { screen(for: tab) }
      }
    }
    .tabViewStyle(.sidebarAdaptable)
    // Here and not on the card, which every tab has one of.
    .onChange(of: store.model.notice?.id) {
      guard let notice = store.model.notice else { return }
      AccessibilityNotification.Announcement(notice.line.text).post()
    }
  }

  @ViewBuilder private func screen(for tab: AppTab) -> some View {
    let link = store.model.link.line
    let notice = store.model.notice
    switch tab {
    case .device:
      DeviceTab(
        stage: store.model.stage, link: link, notice: notice, device: store.model.device,
        settings: store.model.settings, opening: device, isInFront: selected == .device,
        send: { store.send(.device($0)) },
        sendSettings: { store.send(.settings($0)) })
    case .scan:
      ScanTab(
        stage: store.model.stage, link: store.model.link, notice: notice, scan: store.model.scan
      ) {
        store.send(.scan($0))
      }
    case .map:
      TabScreen(link, notice: notice) { MapTab() }
    case .captures:
      TabScreen(link, notice: notice) {
        CapturesTab(
          captures: store.model.captures,
          refresh: { store.send(.captures(.refresh)) },
          openScan: { selected = .scan })
      }
    case .settings:
      TabScreen(link, notice: notice) {
        SettingsTab(settings: store.model.settings, build: .current) { store.send(.settings($0)) }
      }
    }
  }
}

/// The frame of a tab with no buttons of its own: the ground, the core's line as the prompt, its
/// notice while there is one, and the screen's margins. `ActionScreen` is the other tabs'.
private struct TabScreen<Content: View>: View {
  let line: TextLine
  let notice: Notice?
  let content: Content

  @Environment(\.horizontalSizeClass) private var sizeClass

  init(_ line: TextLine, notice: Notice?, @ViewBuilder content: () -> Content) {
    self.line = line
    self.notice = notice
    self.content = content()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: Layout.cardGap(for: sizeClass)) {
      PromptLine(Text(verbatim: line.text), color: line.tone.color)
        .frame(maxWidth: .infinity, alignment: .leading)
        // Past an iPad window's controls, which stand in its row in a narrow window.
        .containerCornerOffset(.leading, sizeToFit: true)
      if let notice { NoticeCard(notice: notice) }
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
