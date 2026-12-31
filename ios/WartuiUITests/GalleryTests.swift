import Testing
import XCUIAutomation

extension AppUITests {
  /// Drives the debug gallery.
  @MainActor
  struct GalleryTests {
    private let fixture = FixtureApp()

    @Test func `channels card changes chart when the switch is tapped`() {
      fixture.launch("gallery-chart-2d")
      defer { fixture.app.terminate() }

      #expect(fixture.appears(fixture.element("channels-glow")))
      fixture.app.buttons["3D"].firstMatch.tap()
      #expect(fixture.appears(fixture.element("channels-boxes")))
      #expect(!fixture.element("channels-glow").exists)
    }
  }
}
