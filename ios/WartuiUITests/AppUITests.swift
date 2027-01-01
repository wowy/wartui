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
  func launch(_ fixture: String, atLargestText: Bool = false) {
    app.launchArguments = ["-WartuiFixture", fixture]
    if atLargestText {
      app.launchArguments += [
        "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL",
      ]
    }
    app.launch()
  }

  /// Opens the app itself, over the real core, with files, settings and keys of this launch's own.
  ///
  /// Each of `settings` is what its key holds for the whole launch: `UserDefaults` reads
  /// `-NAME VALUE` pairs ahead of what is stored, and gives a plain word as text.
  func launchOverScratchStore(settings: [String: String] = [:]) {
    app.launchArguments =
      ["-WartuiStore", "scratch"] + settings.flatMap { ["-\($0.key)", $0.value] }
    app.launch()
  }

  func tab(_ name: String) -> XCUIElement {
    app.tabBars.buttons[name].firstMatch
  }

  func element(_ identifier: String) -> XCUIElement {
    app.descendants(matching: .any)[identifier].firstMatch
  }

  // `waitForExistence` and its siblings pause about a second before their first look. A test that
  // asks one about an element already in its final state spends that second on nothing, so these
  // three look first.

  /// Whether `element` is on screen, waiting only when a first look does not find it.
  func appears(_ element: XCUIElement) -> Bool {
    element.exists || element.waitForExistence(timeout: patience)
  }

  /// Whether `element` is off the screen, waiting only when a first look still finds it.
  func leaves(_ element: XCUIElement) -> Bool {
    !element.exists || element.waitForNonExistence(timeout: patience)
  }

  /// Whether `element` takes a tap, waiting only when a first look finds it missing or disabled.
  func unlocks(_ element: XCUIElement) -> Bool {
    // `exists` first: reading a property of an element that matches nothing fails the test.
    (element.exists && element.isEnabled)
      || element.wait(for: \.isEnabled, toEqual: true, timeout: patience)
  }
}
