import Testing
import XCUIAutomation

/// Every UI test's suite. Serialized, because every test launches the one app.
@Suite(.serialized)
enum AppUITests {}

/// The app under test, opened on a fixture or over a scratch store, so no test reads the
/// simulator's stored settings.
@MainActor
struct FixtureApp {
  let app = XCUIApplication()
  /// A bound on a first launch in a simulator that has just booted, not a wait.
  let patience = 30.0

  /// A test that launches ends its app too (`defer`). Left running, it is ended while the next
  /// test's is starting, and takes that one with it.
  func launch(_ fixture: String) {
    app.launchArguments = ["-WartuiFixture", fixture]
    app.launch()
  }

  /// Opens the app itself, over the real core, with files and keys of this launch's own.
  func launchOverScratchStore() {
    app.launchArguments = ["-WartuiStore", "scratch"]
    app.launch()
  }

  func tab(_ name: String) -> XCUIElement {
    app.tabBars.buttons[name].firstMatch
  }

  func element(_ identifier: String) -> XCUIElement {
    app.descendants(matching: .any)[identifier].firstMatch
  }
}
