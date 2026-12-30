import Foundation
import Testing
import XCUIAutomation

extension AppUITests {
  @MainActor
  struct ScanTests {
    private let fixture = FixtureApp()

    @Test func `running scan shows both counts, the channels and the nodes`() {
      fixture.launch("scan-running")
      defer { fixture.app.terminate() }

      #expect(fixture.element("unique APs").waitForExistence(timeout: fixture.patience))
      #expect(fixture.element("unique APs").value as? String == "about 1,204")
      #expect(fixture.element("unique BLE").value as? String == "about 318")
      #expect(fixture.app.staticTexts["2.4 GHz about 412"].exists)
      #expect(fixture.app.staticTexts["5 GHz about 792"].exists)
      #expect(!fixture.app.staticTexts["6 GHz about 0"].exists)
      #expect(fixture.element("wifi sightings by channel").exists)
      #expect(fixture.element("nodes").label == "14 of 14 ok")
      #expect(fixture.app.buttons["STOP"].exists)
    }

    /// The real core over its simulated device. It waits for no position: a simulated capture has
    /// no source that could give one, so the scan starts at once.
    @Test func `simulated capture runs from START to its summary and back to idle`() {
      fixture.launchOverScratchStore()
      defer { fixture.app.terminate() }
      let app = fixture.app
      let start = app.buttons["START WIFI + BT"]

      #expect(app.buttons["SIMULATE"].waitForExistence(timeout: fixture.patience))
      app.buttons["SIMULATE"].tap()
      #expect(app.staticTexts["simulated"].waitForExistence(timeout: fixture.patience))

      fixture.tab("Scan").tap()
      // Locked until a node is ready.
      #expect(start.wait(for: \.isEnabled, toEqual: true, timeout: fixture.patience))
      start.tap()

      for caption in ["unique APs", "unique BLE"] {
        let counted = app.descendants(matching: .any).matching(
          NSPredicate(format: "label == %@ AND value != 'about 0'", caption))
        #expect(counted.firstMatch.waitForExistence(timeout: fixture.patience), "\(caption)")
      }

      // The first tap asks, and "no" leaves the capture running.
      app.buttons["STOP"].tap()
      #expect(app.alerts["Stop the capture?"].waitForExistence(timeout: fixture.patience))
      app.alerts.buttons["no"].tap()
      #expect(app.alerts.firstMatch.waitForNonExistence(timeout: fixture.patience))
      #expect(app.buttons["STOP"].exists)

      app.buttons["STOP"].tap()
      #expect(app.alerts.buttons["yes"].waitForExistence(timeout: fixture.patience))
      app.alerts.buttons["yes"].tap()
      #expect(app.buttons["DONE"].waitForExistence(timeout: fixture.patience))
      #expect(fixture.element("rows written").exists)
      #expect(!app.buttons["STOP"].exists)

      app.buttons["DONE"].tap()
      #expect(start.waitForExistence(timeout: fixture.patience))
      #expect(!app.buttons["DONE"].exists)
    }
  }
}
