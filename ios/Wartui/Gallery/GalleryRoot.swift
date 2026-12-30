#if DEBUG
  import SwiftUI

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
      case .settingsRefused:
        SettingsRefusedScreen(error: SampleModel.refused, resetFailed: false) {}
      }
    }
  }

  /// The real shell over a fake core, open on one tab.
  private struct ShellFixture: View {
    let tab: AppTab
    @State private var store = AppStore(core: FakeAppCore(SampleModel.noDevice))

    var body: some View {
      Shell(store: store, opening: tab).task { await store.follow() }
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
