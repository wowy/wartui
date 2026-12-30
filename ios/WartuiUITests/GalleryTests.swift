import Testing
import XCUIAutomation

/// Drives the debug gallery, one fixture to a launch.
///
/// Serialized, because every test launches the one app.
@MainActor
@Suite(.serialized)
struct GalleryTests {
  private let app = XCUIApplication()
  /// A bound on a first launch in a simulator that has just booted, not a wait.
  private let patience = 30.0

  /// A test that launches ends its app too (`defer`). Left running, it is ended while the next
  /// test's is starting, and takes that one with it.
  private func launch(_ fixture: String) {
    app.launchArguments = ["-WartuiFixture", fixture]
    app.launch()
  }

  private func element(_ identifier: String) -> XCUIElement {
    app.descendants(matching: .any)[identifier].firstMatch
  }

  @Test func `styles show start, stop and the counts to accessibility`() {
    launch("gallery-styles")
    defer { app.terminate() }

    #expect(app.buttons["START"].waitForExistence(timeout: patience))
    #expect(app.buttons["STOP"].exists)
    #expect(element("unique aps").value as? String == "128,204")
    #expect(element("unique ble").value as? String == "6,318")
  }

  @Test func `channels card changes chart when the switch is tapped`() {
    launch("gallery-chart-2d")
    defer { app.terminate() }

    #expect(element("channels-glow").waitForExistence(timeout: patience))
    app.buttons["3D"].firstMatch.tap()
    #expect(element("channels-boxes").waitForExistence(timeout: patience))
    #expect(!element("channels-glow").exists)
  }
}
