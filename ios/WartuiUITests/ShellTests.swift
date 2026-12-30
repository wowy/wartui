import Testing
import XCUIAutomation

extension AppUITests {
  /// Drives the shell and the refusal screen over canned models.
  @MainActor
  struct ShellTests {
    private let fixture = FixtureApp()

    @Test func `shell shows five tabs and opens each`() {
      fixture.launch("shell-device")
      defer { fixture.app.terminate() }

      #expect(fixture.tab("Device").waitForExistence(timeout: fixture.patience))
      #expect(fixture.tab("Device").isSelected)
      #expect(fixture.app.tabBars.buttons.count == 5)
      // Each tab beside words only its screen shows.
      for (name, words) in [
        ("Scan", "connect a device first"), ("Map", "No position yet"),
        ("Captures", "no captures yet"),
        ("Settings", "about"),
      ] {
        fixture.tab(name).tap()
        #expect(
          fixture.app.staticTexts[words].waitForExistence(timeout: fixture.patience), "\(name)")
        #expect(fixture.tab(name).isSelected, "\(name)")
      }
    }

    @Test func `captures opens the Scan tab when OPEN SCAN is tapped`() {
      fixture.launch("shell-captures")
      defer { fixture.app.terminate() }

      #expect(fixture.app.buttons["OPEN SCAN"].waitForExistence(timeout: fixture.patience))
      fixture.app.buttons["OPEN SCAN"].tap()
      #expect(fixture.app.buttons["START WIFI"].waitForExistence(timeout: fixture.patience))
      #expect(fixture.tab("Scan").isSelected)
    }

    @Test func `refused settings show their title and ask before a reset`() {
      fixture.launch("settings-refused")
      defer { fixture.app.terminate() }

      let title = fixture.app.staticTexts["The settings could not be opened"]
      #expect(title.waitForExistence(timeout: fixture.patience))
      #expect(!fixture.app.tabBars.firstMatch.exists)
      fixture.app.buttons["RESET SETTINGS"].tap()
      #expect(fixture.app.alerts.buttons["yes"].waitForExistence(timeout: fixture.patience))
      #expect(fixture.app.alerts.buttons["no"].exists)
    }
  }
}
