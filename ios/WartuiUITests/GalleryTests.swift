import Testing
import XCUIAutomation

extension AppUITests {
  /// Drives the debug gallery, one fixture to a launch.
  @MainActor
  struct GalleryTests {
    private let fixture = FixtureApp()

    @Test func `styles show start, stop and the counts to accessibility`() {
      fixture.launch("gallery-styles")
      defer { fixture.app.terminate() }

      #expect(fixture.app.buttons["START"].waitForExistence(timeout: fixture.patience))
      #expect(fixture.app.buttons["STOP"].exists)
      #expect(fixture.element("unique APs").value as? String == "about 128,204")
      #expect(fixture.element("unique BLE").value as? String == "about 6,318")
    }

    @Test func `channels card changes chart when the switch is tapped`() {
      fixture.launch("gallery-chart-2d")
      defer { fixture.app.terminate() }

      #expect(fixture.element("channels-glow").waitForExistence(timeout: fixture.patience))
      fixture.app.buttons["3D"].firstMatch.tap()
      #expect(fixture.element("channels-boxes").waitForExistence(timeout: fixture.patience))
      #expect(!fixture.element("channels-glow").exists)
    }
  }
}
