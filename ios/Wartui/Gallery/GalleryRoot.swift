#if DEBUG
  import SwiftUI

  /// A debug build's root: the fixture its launch named, or an index of them all.
  struct GalleryRoot: View {
    var body: some View {
      switch Fixture.requested {
      case .none: GalleryIndex()
      case .fixture(let fixture): FixtureScreen(fixture: fixture)
      case .unknown(let name): UnknownFixture(name: name)
      }
    }
  }

  struct GalleryIndex: View {
    var body: some View {
      NavigationStack {
        List(Fixture.allCases) { fixture in
          NavigationLink(value: fixture) {
            Text(verbatim: fixture.rawValue).themeFont(.body).foregroundStyle(.text)
          }
        }
        .navigationTitle(Text(verbatim: "gallery"))
        .navigationDestination(for: Fixture.self) { FixtureScreen(fixture: $0) }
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
      }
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
    GalleryIndex().preferredColorScheme(.dark)
  }
#endif
