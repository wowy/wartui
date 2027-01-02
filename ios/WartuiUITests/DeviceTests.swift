import Foundation
import Testing
import UIKit
import XCUIAutomation

extension AppUITests {
  @MainActor
  struct DeviceTests {
    private let fixture = FixtureApp()
    private let findHint = "if your device isn't listed, power-cycle it"

    /// No test taps FIND DEVICES or a row: over a real core the phone's own picker follows.
    @Test func `device tab lists the paired devices, shows a connect, and says why one failed`() {
      let app = fixture.app
      defer { app.terminate() }

      fixture.launch("device-paired")
      let remembered = app.buttons["wartui 44:C0, last used"]
      #expect(fixture.appears(remembered))
      #expect(remembered.isEnabled)
      #expect(remembered.frame.height >= 44)
      #expect(app.buttons["wartui 96:C4"].isEnabled)
      #expect(app.staticTexts["paired devices"].exists)
      #expect(app.buttons["FIND DEVICES"].isEnabled)
      #expect(app.staticTexts[findHint].exists)
      #expect(!app.staticTexts["not connected"].exists)
      app.terminate()

      fixture.launch("device-connecting")
      #expect(fixture.appears(app.staticTexts["connecting to 44:C0"]))
      #expect(app.buttons["CANCEL"].isEnabled)
      #expect(!app.buttons["FIND DEVICES"].exists)
      app.terminate()

      fixture.launch("device-problem")
      // As the core words it, by what the app runs on.
      let host = UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone"
      #expect(fixture.appears(app.staticTexts["the device forgot this \(host)"]))
      #expect(
        app.staticTexts[
          "power-cycle the device, then tap TRY AGAIN within 2 minutes to pair again"
        ].exists)
      #expect(app.staticTexts["not connected"].exists)
      #expect(app.buttons["TRY AGAIN"].isEnabled)
      #expect(app.buttons["FIND DEVICES"].isEnabled)
      #expect(app.staticTexts[findHint].exists)
    }

    @Test func `connected device shows each node as a button and an empty slot as none`() {
      fixture.launch("device-connected")
      defer { fixture.app.terminate() }
      let app = fixture.app
      let node = NSPredicate(format: "label MATCHES 'N[0-9]+, .*'")
      let satellites = app.buttons["satellites"]

      #expect(fixture.appears(app.buttons["N4, stale"]))
      #expect(app.buttons.matching(node).count == 13)
      #expect(app.buttons["N13, alive"].frame.height >= 44)
      #expect(!app.descendants(matching: .any)["N14"].exists)
      #expect(app.staticTexts["12 ok, 1 stale"].exists)
      #expect(app.staticTexts["QWIIC GPS receiver"].exists)
      #expect(satellites.exists)
      #expect(satellites.frame.height >= 44)
      #expect(app.buttons["DISCONNECT"].isEnabled)
    }

    /// At a compact width the node has a page of its own, and at a regular one it stands beside the
    /// device's screen.
    @Test func `node's tile opens its card, and POWER-CYCLE asks before it acts`() throws {
      fixture.launch("device-connected")
      defer { fixture.app.terminate() }
      let app = fixture.app
      let tile = app.buttons["N4, stale"]
      let disconnect = app.buttons["DISCONNECT"]
      let powerCycle = app.buttons["POWER-CYCLE N4"]
      let question = app.alerts["Power-cycle N4?"]

      #expect(fixture.appears(tile))
      let isCompact = app.windows.firstMatch.horizontalSizeClass == .compact
      // In the node's own column, since the tile holds the same text.
      let title =
        isCompact
        ? app.navigationBars["N4"]
        : app.scrollViews.containing(.button, identifier: "POWER-CYCLE N4").staticTexts["N4"]
      #expect(app.staticTexts["tap a node"].exists == !isCompact)
      #expect(!title.exists)
      #expect(!tile.isSelected)
      tile.tap()
      #expect(fixture.appears(title))
      // A row is one element: its label, and its value.
      #expect(fixture.appears(fixture.element("address")))
      #expect(fixture.element("address").value as? String == "57:84")
      #expect(fixture.element("sightings").value as? String == 48_912.formatted())
      #expect(powerCycle.isEnabled)
      #expect(powerCycle.frame.height >= 44)

      powerCycle.tap()
      try #require(fixture.appears(question))
      #expect(
        question.staticTexts["It goes off for a second, then boots again."].exists)
      #expect(question.buttons["yes"].exists)
      question.buttons["no"].tap()
      #expect(fixture.leaves(question))
      #expect(title.exists)

      if isCompact {
        title.buttons.firstMatch.tap()
        #expect(fixture.leaves(title))
        #expect(fixture.appears(disconnect))
        #expect(!tile.isSelected)

        // The system's swipe back closes it too.
        tile.tap()
        #expect(fixture.appears(title))
        app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5))
          .press(
            forDuration: 0.1,
            thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)))
        #expect(fixture.leaves(title))
        #expect(fixture.appears(disconnect))
        #expect(!tile.isSelected)
      } else {
        #expect(tile.isSelected)
        #expect(disconnect.isHittable)
      }
    }

    /// The real core over its simulated device. Its notice names the node in the slot it was sent.
    @Test func `POWER-CYCLE's yes goes to the open node's slot`() throws {
      fixture.launchOverScratchStore()
      defer { fixture.app.terminate() }
      let app = fixture.app
      let tile = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'N4, '")).firstMatch
      let question = app.alerts["Power-cycle N4?"]

      #expect(fixture.appears(app.buttons["SIMULATE"]))
      app.buttons["SIMULATE"].tap()
      try #require(fixture.appears(tile))
      tile.tap()
      try #require(fixture.appears(app.buttons["POWER-CYCLE N4"]))
      app.buttons["POWER-CYCLE N4"].tap()
      try #require(fixture.appears(question))
      question.buttons["yes"].tap()

      #expect(fixture.appears(app.staticTexts["N4 power-cycled"]))
    }

    /// Nodes join a run one at a time, so a capture's start and stop each take N4 away for a moment.
    /// Each Device or Scan intent shows the fixture's next model.
    @Test func `open node is back once it has joined a new run, and closed once the device went`()
      throws
    {
      fixture.launch("device-node")
      defer { fixture.app.terminate() }
      let app = fixture.app
      let tile = app.buttons["N4, stale"]
      let start = app.buttons["START WIFI"]
      let powerCycle = app.buttons["POWER-CYCLE N4"]
      let yes = app.alerts["Power-cycle N4?"].buttons["yes"]
      let threeNodes = app.staticTexts["3 ok"]

      // With another tab in front.
      try #require(fixture.appears(powerCycle))
      fixture.open(tab: "Scan")
      try #require(fixture.appears(start))
      start.tap()
      start.tap()
      fixture.open(tab: "Device")
      try #require(fixture.appears(powerCycle))

      // With the node on screen.
      powerCycle.tap()
      try #require(fixture.appears(yes))
      yes.tap()
      #expect(fixture.appears(threeNodes))
      #expect(fixture.leaves(powerCycle))
      app.buttons["DISCONNECT"].tap()
      try #require(fixture.appears(powerCycle))

      powerCycle.tap()
      try #require(fixture.appears(yes))
      yes.tap()
      #expect(fixture.appears(app.buttons["FIND DEVICES"]))
      app.buttons["FIND DEVICES"].tap()
      #expect(fixture.appears(tile))
      #expect(!tile.isSelected)
      #expect(!powerCycle.exists)
    }

    @Test func `satellite's row is one element with its signal and its use`() {
      fixture.launch("device-sky")
      defer { fixture.app.terminate() }

      #expect(fixture.appears(fixture.element("GPS 12, 38 dB-Hz, used")))
      #expect(fixture.element("Galileo 7, 29 dB-Hz").exists)
      #expect(fixture.element("GLONASS 3, not tracked").exists)
    }

    /// The real core over its simulated device. Every question is answered "no".
    @Test func `device's settings stage a change until DISCARD, and ask before they destroy`()
      throws
    {
      fixture.launchOverScratchStore()
      defer { fixture.app.terminate() }
      let app = fixture.app
      let gear = app.buttons["device settings"]
      let title = app.navigationBars["device settings"]
      let done = app.buttons["DONE"]
      let apply = app.buttons["APPLY"]
      let fan = app.steppers["fan"]

      #expect(fixture.appears(app.buttons["SIMULATE"]))
      app.buttons["SIMULATE"].tap()
      try #require(fixture.appears(gear))
      #expect(gear.frame.height >= 44)
      gear.tap()
      try #require(fixture.appears(title))
      #expect(fixture.appears(done))
      #expect(!apply.exists)

      let before = fan.value as? String
      // Down, since the simulated device's fan is at its top.
      fan.buttons["Decrement"].tap()
      #expect(fixture.appears(apply))
      #expect(!done.exists)
      #expect(fan.value as? String != before)
      app.buttons["DISCARD"].tap()
      #expect(fixture.appears(done))
      #expect(!apply.exists)
      #expect(fan.value as? String == before)

      for (button, asked) in [
        ("FORMAT SD CARD", "erase everything on the "), ("FORGET ALL PAIRINGS", "forget every "),
      ] {
        let question = app.alerts.matching(NSPredicate(format: "label BEGINSWITH %@", asked))
          .firstMatch
        if !app.buttons[button].isHittable { app.swipeUp() }
        app.buttons[button].tap()
        try #require(fixture.appears(question), "\(button)")
        #expect(question.buttons["yes"].exists, "\(button)")
        question.buttons["no"].tap()
        #expect(fixture.leaves(question), "\(button)")
        #expect(title.exists, "\(button)")
      }

      done.tap()
      #expect(fixture.leaves(title))
      #expect(fixture.appears(app.buttons["DISCONNECT"]))
    }

    /// The real core over its simulated device, which answers that it holds no pairing any more.
    @Test func `FORGET ALL PAIRINGS's yes has the device forget them`() throws {
      fixture.launchOverScratchStore()
      defer { fixture.app.terminate() }
      let app = fixture.app
      let gear = app.buttons["device settings"]
      let forget = app.buttons["FORGET ALL PAIRINGS"]
      let question = app.alerts["forget every pairing?"]
      let notice = app.staticTexts.matching(
        NSPredicate(format: "label BEGINSWITH 'the device forgot every pairing: '")
      ).firstMatch

      #expect(fixture.appears(app.buttons["SIMULATE"]))
      app.buttons["SIMULATE"].tap()
      try #require(fixture.appears(gear))
      gear.tap()
      try #require(fixture.appears(app.navigationBars["device settings"]))
      if !forget.isHittable { app.swipeUp() }
      forget.tap()
      try #require(fixture.appears(question))
      question.buttons["yes"].tap()

      #expect(fixture.appears(notice))
    }

    /// The real core over its simulated device. In large text, or an iPhone's form scrolls too little
    /// to hide a notice that scrolls with it.
    @Test func `settings sheet says what APPLY did when its form is scrolled down`() throws {
      fixture.launchOverScratchStore(at: .large)
      defer { fixture.app.terminate() }
      let app = fixture.app
      let gear = app.buttons["device settings"]
      let title = app.navigationBars["device settings"]
      let forget = app.buttons["FORGET ALL PAIRINGS"]
      // The tab behind the sheet has the notice too, so only one over the form counts.
      let notices = app.staticTexts.matching(
        NSPredicate(format: "label BEGINSWITH 'settings applied'"))

      #expect(fixture.appears(app.buttons["SIMULATE"]))
      app.buttons["SIMULATE"].tap()
      try #require(fixture.appears(gear))
      gear.tap()
      try #require(fixture.appears(title))
      app.steppers["fan"].buttons["Decrement"].tap()
      #expect(fixture.appears(app.buttons["APPLY"]))
      app.swipeUp()
      #expect(forget.isHittable)

      app.buttons["APPLY"].tap()
      #expect(fixture.appears(app.buttons["DONE"]))
      #expect(fixture.appears(notices.firstMatch))
      let isInSight = notices.allElementsBoundByIndex.contains {
        $0.frame.minY >= title.frame.minY && $0.frame.maxY <= forget.frame.minY && $0.isHittable
      }
      #expect(isInSight)
    }

    /// The real core over its simulated device. The tab comes back in front with the device already
    /// connected, which is when iPadOS works out how far its floating bar reaches. An iPad proves
    /// it: an iPhone's bar stands at the bottom, and CI runs an iPhone alone.
    @Test func `prompt is clear of the tab bar when a connected device goes`() {
      fixture.launchOverScratchStore()
      defer { fixture.app.terminate() }
      let app = fixture.app
      let simulate = app.buttons["SIMULATE"]
      let disconnect = app.buttons["DISCONNECT"]
      let prompt = app.staticTexts["no device"].firstMatch
      let hideSidebar = app.buttons["Hide Sidebar"]

      #expect(fixture.appears(simulate))
      // An iPad in landscape opens the sidebar, which has no bar to stand under. iPadOS keeps it
      // closed for the next launch, so it is opened again after.
      let hadSidebar = hideSidebar.exists
      if hadSidebar { hideSidebar.tap() }
      defer {
        if hadSidebar {
          app.buttons["ToggleSideBar"].tap()
          #expect(fixture.appears(hideSidebar))
        }
      }
      simulate.tap()
      #expect(fixture.appears(disconnect))
      fixture.open(tab: "Scan")
      #expect(fixture.appears(app.buttons["START WIFI"]))
      fixture.open(tab: "Device")
      #expect(fixture.appears(disconnect))
      disconnect.tap()

      #expect(fixture.appears(simulate))
      // Over the bar on an iPhone, and under it on an iPad.
      let (line, bar) = (prompt.frame, fixture.tab("Device").frame)
      #expect(line.maxY <= bar.minY || line.minY >= bar.maxY)
    }

    @Test func `device tab's buttons scroll with its content at the largest text size`() {
      fixture.launch("device-problem", at: .largest)
      defer { fixture.app.terminate() }
      let app = fixture.app
      let find = app.buttons["FIND DEVICES"]
      let tabBar = app.tabBars.firstMatch

      #expect(fixture.appears(app.staticTexts["not connected"]))
      // An iPad has no bar at the bottom, and room for it all in portrait.
      let bottom = tabBar.exists ? tabBar.frame.minY : app.windows.firstMatch.frame.maxY
      if tabBar.exists { #expect(find.frame.maxY > bottom) }
      // Each swipe moves most of a screen, so the button is one or two away.
      for _ in 0..<4 where find.frame.maxY > bottom { app.swipeUp() }

      #expect(find.isHittable)
      #expect(find.frame.maxY <= bottom)
      #expect(find.frame.minY > app.buttons["TRY AGAIN"].frame.maxY)
    }

    /// The real core over its simulated device, with a capture running.
    @Test func `DISCONNECT asks first when a capture runs, and then lets the device go`() throws {
      fixture.launchOverScratchStore()
      defer { fixture.app.terminate() }
      let app = fixture.app
      let disconnect = app.buttons["DISCONNECT"]
      let question = app.alerts["stop the capture and disconnect?"]
      let saved = app.staticTexts.matching(
        NSPredicate(format: "label BEGINSWITH 'disconnected; ' AND label ENDSWITH '.db saved'")
      ).firstMatch

      #expect(fixture.appears(app.buttons["SIMULATE"]))
      app.buttons["SIMULATE"].tap()
      #expect(fixture.appears(disconnect))
      fixture.open(tab: "Scan")
      #expect(fixture.unlocks(app.buttons["START WIFI"]))
      app.buttons["START WIFI"].tap()
      #expect(fixture.appears(app.buttons["STOP"]))

      fixture.open(tab: "Device")
      #expect(fixture.appears(disconnect))
      disconnect.tap()
      try #require(fixture.appears(question))
      question.buttons["no"].tap()
      #expect(fixture.leaves(question))
      fixture.open(tab: "Scan")
      #expect(fixture.appears(app.buttons["STOP"]))

      fixture.open(tab: "Device")
      #expect(fixture.appears(disconnect))
      disconnect.tap()
      #expect(fixture.appears(question.buttons["yes"]))
      question.buttons["yes"].tap()
      // First, since the core takes the notice away after 8 s.
      #expect(fixture.appears(saved))
      #expect(fixture.appears(app.buttons["FIND DEVICES"]))
      #expect(!disconnect.exists)
    }
  }
}
