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

      #expect(fixture.appears(fixture.element("unique APs")))
      #expect(fixture.element("unique APs").value as? String == "about 1,204")
      #expect(fixture.element("unique BLE").value as? String == "about 318")
      #expect(fixture.app.staticTexts["2.4 GHz about 412"].exists)
      #expect(fixture.app.staticTexts["5 GHz about 792"].exists)
      #expect(!fixture.app.staticTexts["6 GHz about 0"].exists)
      #expect(fixture.element("wifi sightings by channel").exists)
      #expect(fixture.element("nodes").label == "14 of 14 ok")
      #expect(fixture.app.buttons["STOP"].exists)
    }

    @Test func `summary's row is one element with its label and its spoken value`() {
      fixture.launch("scan-summary")
      defer { fixture.app.terminate() }

      #expect(fixture.appears(fixture.element("rows written")))
      #expect(fixture.element("rows written").value as? String == 55_116.formatted())
      #expect(fixture.element("2.4 GHz").value as? String == "about 412")
      #expect(!fixture.app.staticTexts["about 412"].exists)
    }

    /// The real core over its simulated device. It waits for no position: a simulated capture has
    /// no source that could give one, so the scan starts at once.
    @Test func `simulated capture runs from START to its summary and back to idle`() {
      fixture.launchOverScratchStore()
      defer { fixture.app.terminate() }
      let app = fixture.app
      let start = app.buttons["START WIFI + BT"]

      #expect(fixture.appears(app.buttons["SIMULATE"]))
      app.buttons["SIMULATE"].tap()
      #expect(fixture.appears(app.staticTexts["simulated"]))

      fixture.tab("Scan").tap()
      // Locked until a node is ready.
      #expect(fixture.unlocks(start))
      start.tap()

      // The caption's own text has the same label and no value, so it matches at once unless the
      // value must be a count.
      for caption in ["unique APs", "unique BLE"] {
        let counted = app.descendants(matching: .any).matching(
          NSPredicate(
            format: "label == %@ AND value BEGINSWITH 'about ' AND value != 'about 0'", caption))
        #expect(fixture.appears(counted.firstMatch), "\(caption)")
      }

      // The first tap asks, and "no" leaves the capture running.
      app.buttons["STOP"].tap()
      #expect(fixture.appears(app.alerts["Stop the capture?"]))
      app.alerts.buttons["no"].tap()
      #expect(fixture.leaves(app.alerts.firstMatch))
      #expect(app.buttons["STOP"].exists)

      app.buttons["STOP"].tap()
      #expect(fixture.appears(app.alerts.buttons["yes"]))
      app.alerts.buttons["yes"].tap()
      #expect(fixture.appears(app.buttons["DONE"]))
      #expect(fixture.element("rows written").exists)
      #expect(!app.buttons["STOP"].exists)

      app.buttons["DONE"].tap()
      #expect(fixture.appears(start))
      #expect(!app.buttons["DONE"].exists)
    }
  }
}
