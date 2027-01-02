import Testing
import XCUIAutomation

extension AppUITests {
  /// Drives the shell, over canned models and over the real core.
  @MainActor
  struct ShellTests {
    private let fixture = FixtureApp()

    @Test func `shell opens its five tabs when tapped, and Scan when OPEN SCAN is tapped`() {
      fixture.launch("shell-device")
      defer { fixture.app.terminate() }

      #expect(fixture.appears(fixture.tab("Device")))
      #expect(fixture.tab("Device").isSelected)
      // Each tab beside words only its screen shows.
      for (name, words) in [
        ("Scan", "connect a device first"), ("Map", "No position yet"),
        ("Settings", "about"), ("Device", "if your device isn't listed, power-cycle it"),
        ("Captures", "no captures yet"),
      ] {
        fixture.open(tab: name)
        #expect(fixture.appears(fixture.app.staticTexts[words]), "\(name)")
        #expect(fixture.tab(name).isSelected, "\(name)")
      }

      // The walk ends on Captures, so only the button can bring Scan back.
      fixture.app.buttons["OPEN SCAN"].tap()
      #expect(fixture.appears(fixture.app.staticTexts["connect a device first"]))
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
      fixture.open(tab: "Scan")
      #expect(fixture.appears(lock))
      #expect(!app.buttons["START WIFI"].isEnabled)

      // "no" keeps the stored list, and the button can ask again.
      fixture.open(tab: "Settings")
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

      fixture.open(tab: "Scan")
      #expect(fixture.appears(app.staticTexts["connect a device first"]))
      #expect(!lock.exists)
    }
  }
}
