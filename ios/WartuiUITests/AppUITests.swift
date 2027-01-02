import Testing
import XCUIAutomation

/// Every UI test's suite. Serialized, because every test launches the one app.
@Suite(.serialized)
enum AppUITests {}

/// The text size the app under test is launched at.
enum TextSize {
  case standard
  /// The largest of the normal sizes.
  case large
  /// The largest of the accessibility sizes.
  case largest

  fileprivate var arguments: [String] {
    switch self {
    case .standard: []
    case .large: ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryXXXL"]
    case .largest:
      ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"]
    }
  }
}

/// The app under test, opened on a fixture or over a scratch store, so no test reads the
/// simulator's stored settings.
@MainActor
struct FixtureApp {
  let app = XCUIApplication()
  /// A bound on a first launch in a simulator that has just booted, not a wait.
  let patience = 30.0

  /// A test that launches ends its app too (`defer`). Left running, it is ended while the next
  /// test's is starting, and takes that one with it.
  func launch(_ fixture: String, at textSize: TextSize = .standard) {
    app.launchArguments = ["-WartuiFixture", fixture] + textSize.arguments
    app.launch()
  }

  /// Opens the app itself, over the real core, with files, settings and keys of this launch's own.
  ///
  /// Each of `settings` is what its key holds for the whole launch: `UserDefaults` reads
  /// `-NAME VALUE` pairs ahead of what is stored, and gives a plain word as text.
  func launchOverScratchStore(
    settings: [String: String] = [:], at textSize: TextSize = .standard
  ) {
    app.launchArguments =
      ["-WartuiStore", "scratch"] + settings.flatMap { ["-\($0.key)", $0.value] }
      + textSize.arguments
    app.launch()
  }

  /// A tab's button in an iPhone's bar or in iPadOS's floating one, or its cell in the sidebar that
  /// takes the floating bar's place. iPadOS exposes no `TabBar` element for either of its own.
  func tab(_ name: String) -> XCUIElement {
    let kinds = [XCUIElement.ElementType.button, .cell].map(\.rawValue)
    return app.descendants(matching: .any)
      .matching(NSPredicate(format: "label == %@ AND elementType IN %@", name, kinds))
      .firstMatch
  }

  /// Opens a tab. An iPad mini in portrait has no room for the whole floating bar. At launch its
  /// last tab is there but takes no tap, and once the bar is dragged along its first is gone.
  func open(tab name: String) {
    let tab = tab(name)
    if tab.exists {
      tab.tap()
      guard !tab.isSelected, !tab.wait(for: \.isSelected, toEqual: true, timeout: 2) else { return }
      self.tab("Captures").press(forDuration: 0.1, thenDragTo: self.tab("Device"))
    } else {
      self.tab("Scan").press(forDuration: 0.1, thenDragTo: self.tab("Captures"))
    }
    tab.tap()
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
