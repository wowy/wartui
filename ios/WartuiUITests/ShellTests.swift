import Testing
import XCUIAutomation

extension AppUITests {
  /// Drives the shell, over canned models and over the real core.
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

    /// The real core, over an excluded list stored as text and not as a list.
    @Test func `unreadable excluded list locks the scan until a new one is started`() {
      fixture.launchOverScratchStore(settings: ["excluded-ssids": "example"])
      defer { fixture.app.terminate() }
      let app = fixture.app
      let fault = app.staticTexts[
        "excluded ssids could not be read: start a new list to scan again"]
      let lock = app.staticTexts[
        "the excluded ssids could not be read: start a new list in Settings"]
      let startNewList = app.buttons["START NEW LIST"]
      let question = app.alerts["Start a new list?"]

      #expect(fixture.appears(fixture.tab("Scan")))
      fixture.tab("Scan").tap()
      #expect(fixture.appears(lock))
      #expect(!app.buttons["START WIFI"].isEnabled)

      // "no" keeps the stored list, and the button can ask again.
      fixture.tab("Settings").tap()
      #expect(fixture.appears(fault))
      startNewList.tap()
      #expect(fixture.appears(question.buttons["no"]))
      #expect(
        question.staticTexts[
          "the networks you excluded before will be recorded until you add them again"
        ].exists)
      question.buttons["no"].tap()
      #expect(fixture.leaves(question))
      #expect(fault.exists)

      startNewList.tap()
      #expect(fixture.appears(question.buttons["yes"]))
      question.buttons["yes"].tap()
      #expect(fixture.leaves(startNewList))
      #expect(!fault.exists)
      #expect(fixture.leaves(question))

      fixture.tab("Scan").tap()
      #expect(fixture.appears(app.staticTexts["connect a device first"]))
      #expect(!lock.exists)
    }
  }
}
