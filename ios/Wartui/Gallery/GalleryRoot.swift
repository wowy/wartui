#if DEBUG
  import SwiftUI
  import WartuiCore

  /// A debug build's root: the fixture its launch named, or the app.
  struct GalleryRoot<Content: View>: View {
    @ViewBuilder let app: Content

    var body: some View {
      switch Fixture.requested {
      case .none: app
      case .fixture(let fixture): FixtureScreen(fixture: fixture)
      case .unknown(let name): UnknownFixture(name: name)
      }
    }
  }

  struct FixtureScreen: View {
    let fixture: Fixture

    var body: some View {
      switch fixture {
      case .colors: ColorsGallery()
      case .type: TypeGallery()
      case .styles: StylesGallery()
      case .chart2D: ChartGallery(style: .glow)
      case .chart3D: ChartGallery(style: .boxes)
      case .shellDevice: ShellFixture(tab: .device)
      case .shellScan: ShellFixture(tab: .scan)
      case .shellMap: ShellFixture(tab: .map)
      case .shellCaptures: ShellFixture(tab: .captures)
      case .shellSettings: ShellFixture(tab: .settings)
      case .devicePaired: ShellFixture(tab: .device, model: SampleModel.paired)
      case .deviceConnecting: ShellFixture(tab: .device, model: SampleModel.connecting)
      case .deviceProblem: ShellFixture(tab: .device, model: SampleModel.problem)
      case .deviceNotice: ShellFixture(tab: .device, model: SampleModel.disconnected)
      case .deviceSimulated: ShellFixture(tab: .device, model: SampleModel.idle)
      case .deviceConnected: ShellFixture(tab: .device, model: SampleModel.connected)
      case .deviceSky:
        ShellFixture(tab: .device, model: SampleModel.connectedSky, isSkyOpen: true)
      case .deviceNode: ShellFixture(tab: .device, model: SampleModel.connected, openNode: 3)
      case .scanIdle: ShellFixture(tab: .scan, model: SampleModel.idle)
      case .scanWaiting: ShellFixture(tab: .scan, model: SampleModel.waiting)
      case .scanRunning: ShellFixture(tab: .scan, model: SampleModel.running)
      case .scanRunningWifi: ShellFixture(tab: .scan, model: SampleModel.runningWifi)
      case .scanLinkDown: ShellFixture(tab: .scan, model: SampleModel.runningLinkDown)
      case .scanStopping: ShellFixture(tab: .scan, model: SampleModel.stopping)
      case .scanSummary: ShellFixture(tab: .scan, model: SampleModel.summary)
      case .scanListUnreadable:
        ShellFixture(tab: .scan, model: SampleModel.idleListUnreadable)
      case .settingsListUnreadable:
        ShellFixture(tab: .settings, model: SampleModel.listUnreadable)
      case .settingsNewList: ShellFixture(tab: .settings, model: SampleModel.newList)
      }
    }
  }

  /// The real shell over a fake core, open on one tab.
  private struct ShellFixture: View {
    let tab: AppTab
    let isSkyOpen: Bool
    let openNode: UInt8?
    @State private var store: AppStore

    init(
      tab: AppTab, model: AppModel = SampleModel.noDevice, isSkyOpen: Bool = false,
      openNode: UInt8? = nil
    ) {
      self.tab = tab
      self.isSkyOpen = isSkyOpen
      self.openNode = openNode
      _store = State(initialValue: AppStore(core: FakeAppCore(model)))
    }

    var body: some View {
      Shell(store: store, opening: tab, isSkyOpen: isSkyOpen, openNode: openNode)
        .task { await store.follow() }
    }
  }

  private struct UnknownFixture: View {
    let name: String

    var body: some View {
      GalleryScreen(title: "no such fixture") {
        Text(verbatim: "\(name) is not a fixture. The names are:").foregroundStyle(.fault)
        ForEach(Fixture.allCases) { fixture in
          Text(verbatim: fixture.rawValue)
        }
      }
    }
  }

  #Preview {
    FixtureScreen(fixture: .styles).preferredColorScheme(.dark)
  }
#endif
