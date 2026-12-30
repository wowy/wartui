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

      #expect(fixture.appears(fixture.tab("Device")))
      #expect(fixture.tab("Device").isSelected)
      #expect(fixture.app.tabBars.buttons.count == 5)
      // Each tab beside words only its screen shows.
      for (name, words) in [
        ("Scan", "connect a device first"), ("Map", "No position yet"),
        ("Captures", "no captures yet"),
        ("Settings", "about"),
      ] {
        fixture.tab(name).tap()
        #expect(fixture.appears(fixture.app.staticTexts[words]), "\(name)")
        #expect(fixture.tab(name).isSelected, "\(name)")
      }
    }

    @Test func `captures opens the Scan tab when OPEN SCAN is tapped`() {
      fixture.launch("shell-captures")
      defer { fixture.app.terminate() }

      #expect(fixture.appears(fixture.app.buttons["OPEN SCAN"]))
      fixture.app.buttons["OPEN SCAN"].tap()
      #expect(fixture.appears(fixture.app.buttons["START WIFI"]))
      #expect(fixture.tab("Scan").isSelected)
    }

    @Test func `refused settings show their title and ask before a reset`() {
      fixture.launch("settings-refused")
      defer { fixture.app.terminate() }

      let title = fixture.app.staticTexts["The settings could not be opened"]
      #expect(fixture.appears(title))
      #expect(!fixture.app.tabBars.firstMatch.exists)
      fixture.app.buttons["RESET SETTINGS"].tap()
      #expect(fixture.appears(fixture.app.alerts.buttons["yes"]))
      #expect(fixture.app.alerts.buttons["no"].exists)
    }
  }
}
