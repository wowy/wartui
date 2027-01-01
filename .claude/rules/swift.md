---
paths:
  - "ios/**"
  - "**/*.swift"
  - "crates/wartui-ffi/swift/**"
  - "crates/wartui-ffi/smoke/swift/**"
---

# Swift standards

How Swift is written here, for iOS and iPadOS: the package over the binding, the binding's smoke
program and the app. AGENTS.md § "Conventions" holds the rules for prose, names and commits, which
bind Swift too. `.claude/rules/android.md` also loads under `crates/wartui-ffi/`: its Kotlin rules,
Mockito among them, do not bind Swift.

## Commands

```sh
crates/wartui-ffi/package/build.sh ios                     # the XCFramework and the generated Swift
crates/wartui-ffi/package/build.sh ios --simulator         # the same for a simulator alone, in half the time
crates/wartui-ffi/smoke/run.sh swift                       # the smoke program, end to end
(cd crates/wartui-ffi/swift && xcodebuild test -scheme WartuiCore \
  -destination 'platform=iOS Simulator,name=NAME')         # a simulator `xcrun simctl list devices` shows

tools/ios/build-info.sh                                    # the version and commit the app says it is
(cd ios && xcodebuild test -project Wartui.xcodeproj -scheme Wartui \
  -destination 'platform=iOS Simulator,name=NAME')         # the app, its unit tests and its UI tests
tools/ios/previews.sh OUT_DIR [FIXTURE...]                 # each fixture screen as a PNG, at three widths, or those named
xcodebuild -downloadComponent MetalToolchain               # once per Xcode: the app's shader needs it

git ls-files -co --exclude-standard '*.swift' | xargs swift format lint --strict   # the Swift's format
git ls-files -co --exclude-standard '*.swift' | xargs swift format --in-place      # fixes it
```

The format commands name files through git, so they skip what `.gitignore` covers: the generated
`WartuiCore.swift` and `.build/`. Both are build output. Never edit, format or commit them.

The app builds against the XCFramework, so `build.sh ios` runs before its first build, and it
builds for an arm64 simulator alone: the XCFramework holds no Intel simulator slice. Xcode makes
the `Wartui` scheme itself, and the project commits none.

The app holds a Metal shader, so it builds only with Xcode's Metal Toolchain component, which
Xcode does not install on its own. A build without it stops at "missing Metal Toolchain".
`xcodebuild -showComponent MetalToolchain` says whether it is there.

**The project's build settings live in `ios/Config/Wartui.xcconfig`**, and a target's own in the
project file. A setting made in Xcode's editor lands in the project file and overrides the
xcconfig: move a project-wide one to the xcconfig. Every warning is an error in all three targets.
`ios/Config/Build.xcconfig` names the version and the commit the app says it is. `build.sh ios`
writes it through `tools/ios/build-info.sh`, and Xcode reads it before a build starts, so run the
script again when the commit a build names matters. The repository names no signing team: a
device build takes one from `ios/Config/Local.xcconfig`, which git ignores
(`Local.xcconfig.example`). The bundle identifier is `WARTUI_BUNDLE_ID` in
`ios/Config/Signing.xcconfig`, which the three targets build theirs from and `Local.xcconfig` may
set, so a script reads it from the built app and never writes it out.

`ios/Config` is a group in the project, not a synchronized folder like the three source folders:
each configuration names `Config/Wartui.xcconfig` by a reference into the project's file list
(`"file"` in `project.xcproj`), which a synchronized folder cannot be the target of. A file added
to `ios/Config` shows in Xcode only once the group lists it. Xcode keeps this form when it saves
the project.

## Swift

- Swift 6.4 or later, in the Swift 6 language mode, for iOS and iPadOS 27 and later. Write no
  `#available` check and no fallback for an older system.
- Write Swift, not translated Rust or Kotlin. Prefer values and protocols to class trees, `some`
  and generics to type erasure, and name things as the
  [API Design Guidelines](https://www.swift.org/documentation/api-design-guidelines/) say. Do not
  copy the Android app's ViewModels, `StateFlow`s or kit: a screen follows SwiftUI's data flow.
- Rules stay in Rust. `wartui-app` decides what a view shows, as plain data. Swift draws what the
  binding gives it and words it; it does not derive it again.
- `swift format` formats the code, on its defaults: 100 columns and a 2-space indent. Add no
  `.swift-format` file and no `// swift-format-ignore` unless the plan says to.
- Leave no compiler warning. Fix it; do not silence it. The package's test target turns warnings
  into errors.
- Prefer `struct` and `enum`, and `let` over `var`. Use a `final class` only where identity is
  the point.
- Model a closed set as an `enum`. Match this project's enums and the binding's with a `switch`
  that has no `default`, so a new case fails to compile. An Apple enum that is not frozen takes
  `@unknown default`.
- No `!`, `try!`, `as!` or implicitly unwrapped optional in main code. Put absence in the type and
  handle it.
- An expected failure is a typed value or a typed throw (`throws(E)`). An untyped error is a bug or
  an I/O fault. Catch the narrowest type, and never swallow `CancellationError`.
- Default to `private`, then internal. `public` is for a package's surface.
- Add no dependency unless the plan names it. Apple's frameworks and `WartuiCore` cover the app.
- A `///` comment says why a thing is shaped as it is, not what the code does.

## Concurrency

- Structured first: `async let`, a task group, or SwiftUI's `.task`, which cancels with its view.
- Start an unstructured `Task` only where a synchronous callback enters async code, and keep it
  where something owns and cancels it. No `Task.detached`.
- The app's code is `@MainActor` by default. Mark work that leaves the main actor `@concurrent`.
- A binding call that blocks, such as the map's tile read, stays off the main actor and out of a
  `@concurrent` function: the cooperative pool has a thread for each core, and a blocked one
  stalls every task. Run it on the worker thread of the Apple API that asks for it. Where there is
  none, the plan names the route. `crates/wartui-ffi/README.md` says which calls block.
- Shared mutable state lives in an `actor`. An actor is reentrant: assume nothing about its state
  across an `await`.
- State a synchronous callback touches, such as a binding callback's, sits in a `Mutex`
  (`Synchronization`).
- No GCD, `Thread`, `NSLock`, semaphore or Combine. The compiler cannot check what a queue or a
  lock guards: such state needs `@unchecked Sendable`, which turns its data-race proof off. A
  queue's block also has no parent task, so nothing owns or cancels it.
- One queue is fine: the one an Apple API asks for, such as `CBCentralManager(delegate:queue:)`.
  An adapter hands that stack's own calls to it, as the binding's contract says. No other work is
  dispatched onto a queue.
- No `@unchecked Sendable`, `nonisolated(unsafe)` or `@preconcurrency` unless the plan names it.
- Turn a delegate's callbacks into an `AsyncStream`. Resume a continuation exactly once.
- Cancellation is cooperative: check for it in long work, and clean up in `defer`.
- The binding calls a phone's adapter on any thread. An adapter method returns at once and answers
  its request exactly once, canceled or not (`crates/wartui-ffi/README.md` § "What a phone's
  adapter keeps to").
- Take a `Clock` as a parameter wherever code waits, so a test does not.

## UI

- SwiftUI. Bridge to UIKit only when the plan names the bridge and SwiftUI has no equivalent.
- **Search before planning or building an element.** Look for a native fit first, in the SDK's
  own interface and in [Apple's documentation](https://developer.apple.com/documentation/swiftui):

  ```sh
  sdk=$(xcrun --sdk iphonesimulator --show-sdk-path)
  grep -n 'public struct Gauge' \
    "$sdk"/System/Library/Frameworks/SwiftUI{,Core}.framework/Modules/*.swiftmodule/arm64-apple-ios-simulator.swiftinterface
  ```

  The interface is the record of what this SDK offers. Check an API there before using it rather
  than trusting memory of an earlier SDK.
- Prefer a native element to one drawn here: `NavigationStack` and `NavigationSplitView`,
  `TabView` with `Tab` and `.sidebarAdaptable`, `List`, `Form`, `LabeledContent`, `Gauge`,
  `ContentUnavailableView`, sheets, alerts and confirmation dialogs, toolbars, `ShareLink`,
  MapKit's `Map` and Swift Charts. A custom component needs the plan to name it, with the native
  options it ruled out. A `NavigationSplitView` does not go inside a tab beside a screen that is not
  one, for the reason in `DeviceTab`'s doc comment (`ios/Wartui/Device/DeviceTab.swift`).
- Follow Apple's Human Interface Guidelines:
  [Designing for iOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-ios)
  and
  [Designing for iPadOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-ipados).
- **The look is wartui's, on native elements**: a glass terminal. The system's glass sits over a
  dark ground, a prompt heads a screen, and the CRT shows in places. The app's theme holds its
  colors and type as tokens. A view takes both from the theme, never from a literal or a system
  semantic color.
- `ios/Wartui/Theme/` is where the tokens and the styles live. Only `TonedText.swift` there imports
  `WartuiCore`, so a widget's target can take the rest of the folder.
- **Three folders name the binding's objects**, `TonedText.swift` aside: `ios/Wartui/Core/`, which
  holds the `AppCore` seam, its launch and the `AppStore` the views read, `ios/Wartui/Stores/`,
  the app's `UserDefaults` and the Keychain, and `ios/Wartui/Bluetooth/`, the binding's radio and
  device picker. A view takes the binding's model values from the store and sends its intents
  through it.
- `ios/Wartui/Shell/` holds the tabs and the frame of a screen with buttons (`ActionScreen`).
  `ios/Wartui/Device/` and `ios/Wartui/Scan/` hold those
  two tabs' screens. A tab with a screen of its own gets a folder.
- **A fixture is a screen a debug build opens at launch**, by `-WartuiFixture NAME`
  (`ios/Wartui/Gallery/Fixture.swift`): the theme's gallery (`gallery-*`), each tab with no device
  (`shell-*`), the Device tab's other states, its open node, satellites and settings sheet among
  them (`device-*`), each stage of a capture (`scan-*`), and the excluded list that could not be
  read (`scan-list-unreadable`, `settings-*`). It draws canned models from a `FakeAppCore` and opens
  no store. With no argument the app itself opens. A UI test names a fixture, or a scratch store, so
  it never reads the simulator's stored settings.
- **`-WartuiStore scratch` opens the app itself over files of that launch's own**, in the temporary
  directory, with a defaults suite and a Keychain service to match (`BindingLaunch.scratch`,
  `ios/Wartui/Core/AppLaunch.swift`). It is for a UI test over the real core, and only a debug
  build reads it.
- The app is dark only. It sets the dark color scheme at its root (`preferredColorScheme`), and a
  token has one value.
- Type is the system's monospaced design, SF Mono, in text styles that follow Dynamic Type
  (`fontDesign(.monospaced)`). The app bundles no font.
- Wi-Fi and Bluetooth each have a color of their own, and a figure wears its radio's color on
  every screen.
- A card is the system's glass (`glassEffect`, grouped in a `GlassEffectContainer`), tinted by the
  theme. Draw no blur and no material by hand.
- Restyle a control through `tint` first, then its style protocol and the modifiers made for it:
  `ButtonStyle`, `ToggleStyle`, `GaugeStyle`, `LabeledContentStyle`, `listRowBackground` and
  `scrollContentBackground`. Never draw a control outside its style to change its look: a redrawn
  one loses its accessibility and its pointer and keyboard behavior.
- A custom style's `makeBody` draws the whole control, so it can lose them too. A plan that names
  one says how its label, value, trait and action are kept, and the style is checked with
  VoiceOver and a keyboard before it is reported done.
- The system's chrome stays the system's: bars, sheets, alerts, menus and the keyboard. The theme
  reaches it through `tint` alone. Set no background on a bar or a sheet (`toolbarBackground`,
  `presentationBackground`): one can take the system's glass away. Draw no bar and no sheet by
  hand.
- Icons are SF Symbols.
- **A CRT effect is a shader**, applied with `layerEffect`, `colorEffect` or `distortionEffect`,
  on a piece the plan names. It sits on the glance pieces and on screens with little to read: the
  counts, launch and the empty states. The channel bars carry none. Never on a list, a form or a
  sheet.
  - Text under an effect stays text, so VoiceOver reads it and Dynamic Type sizes it.
  - An effect is off under Reduce Motion, Increase Contrast and Low Power Mode. The piece reads
    the same without it.
- **The channel bars come in two styles**, glow and 3D, and a switch on their card picks one.
- The AP and BLE counts are the glance values and stay big: a large text style with
  `.monospacedDigit()`, not digits drawn by hand.
- Adapt by size class, never by device idiom. An iPad window resizes and turns, and takes a
  keyboard and a pointer.
- Accessibility is part of done: VoiceOver labels, the accessibility text sizes, 44-point
  targets, and Reduce Motion.
- **An iPhone mini targets the normal text sizes.** The accessibility text sizes are built for and
  checked on the iPhone 17 and the iPad mini, never at 375 pt. A layout that breaks only at an
  accessibility size on a mini is not a fault: a plan asks for no work on it, a developer does
  none, and a review finding on it is declined by this rule.
- State uses Observation: `@Observable`, `@State`, `@Bindable` and `@Environment`. No
  `ObservableObject` or `@Published`.
- Keep a view small, and do no work in `body`. A component gets a `#Preview`.
- Text the operator reads lives in a String Catalog. The board is "the device", never "bridge",
  and a screen says what the operator sees, not which chip does it (AGENTS.md § Conventions).
- No line a screen shows takes an error's `localizedDescription`. A screen picks its line by the
  error's kind. The error's text goes to a `Logger` only where `.claude/rules/operator-text.md`
  allows: a Keychain error logs the step and its status code, never a key's text.
  No API key and no excluded SSID is logged, at any privacy level.

## Design

The app is designed in Sketch. `.claude/rules/design.md` holds what both apps' documents share:
reaching Sketch, which side is the record, synthetic mock data and who writes. This app's rules:

- **The document** is "iOS App" (`03A6AA93-7BC3-4625-8C0C-32F96F8EB164`), in the Sketch workspace.
- **Four pages hold everything.** Tokens shows the color variables and text styles, Sketch's own
  Symbols page holds the styled pieces, Screens holds each screen's frames, and Directions holds
  explorations of the look. Make a page that is missing rather than drawing on another.
- **Names follow the code.** A color variable and a text style carry their token's name in the
  theme, and a symbol the name of the style or the view it stands for.
- **A screen's frame is built from this document's symbols**, as its view is built from styled
  native elements. The "Apple iOS 27 UI Kit" library supplies the system's parts, the status bar,
  the bars, a sheet and the keyboard, and the native control a symbol styles. Apple publishes it
  as the [iOS and iPadOS 27 UI Kit](https://www.sketch.com/s/04c24d8b-38fb-4afb-8836-36617e022f02).
  A plan names the SwiftUI element each symbol stands for, and the style it wears, as § "UI" asks.
- **A frame never overrides § "UI".** A frame that draws a control SwiftUI has rather than
  styling it, or uses a color or a type size outside the tokens, is a fault in the frame. Report
  it and build the styled native element.
- **A frame draws a CRT effect as an approximation**, on a layer named for the effect. The
  shader is the record of how it looks.
- **Nothing is built from the Directions page.** Its colors and type are literals, not variables
  or text styles. A direction that is picked goes to the theme in code first, then to Tokens. The
  look is its row C, "Glass terminal".
- **iPhone and iPad are both targets, and iPadOS is designed, not scaled up.** A screen has an
  iPhone frame, and iPad frames at a regular and a compact width, since an iPad window resizes and
  § "UI" adapts by size class.
- **The widths a screen is drawn at**: 402 pt, an iPhone 17's, where it is designed first;
  375 pt, an iPhone 13 mini's at its default display setting and the narrowest supported; and
  744 pt, an iPad mini's in portrait. The 375 pt frame may give something up, and says what in a
  note beside it.
- **A screen whose layout changes there has two more iPad frames**: 1133 pt, an iPad mini's in
  landscape, and a compact iPad window, drawn 375 pt wide.
- **The iPad frames show what iPadOS adds**: the sidebar the tabs adapt into, a split view where a
  list has a detail, and both orientations.
- **The app icon** starts from Apple's
  [App Icon Template](https://sketch.com/s/a443d962-d989-4c5b-b1db-fb7fb3946995). The bear comes
  from `assets/DeadBearRacing/logo`.
- **Check a view against its frame** from a PNG. `tools/ios/previews.sh` draws each fixture at the
  three widths. For a view no fixture shows, report the comparison as not made rather than judging
  a frame against the code by reading it.

## Tests

- Swift Testing (`import Testing`): `@Test`, `@Suite`, `#expect` and `#require`. A UI test is
  Swift Testing too, and drives the app through `XCUIAutomation` (`XCUIApplication`). No XCTest.
- Name a test as a lowercase sentence in backticks, in the order `.claude/rules/rust.md` gives
  (component, action, when condition):
  `` @Test func `engine increments reboot counter when heartbeat counter decreases`() ``. Main
  code keeps ordinary names.
- Use `arguments:` when one behavior is checked over a table of inputs. Use separate tests when
  the behavior differs.
- Use `confirmation` for a callback that must arrive.
- A UI test's suite goes inside `AppUITests`, which is serialized: every one launches the one app.
- Keep a UI test well under 30 seconds on a Mac. A local run records the screen through each test,
  and under a recording a test that runs past 30 seconds after another fails from that point and
  ends with "Failed to terminate". CI runs with screenshots (`.claude/rules/ci.md`).
- A UI test asks `FixtureApp` whether an element appears, leaves or unlocks (`appears`, `leaves`,
  `unlocks`). It never calls `waitForExistence` or its siblings itself: each pauses about a second
  before its first look. It opens a tab through `FixtureApp` too (`open(tab:)`), since iPadOS's
  floating bar and its sidebar are no `TabBar` element.
- Write a fake by hand, behind a protocol this project owns, at a boundary. Add no mocking
  library: Swift cannot make a conforming type at run time, so each one generates code and brings
  a dependency.
- Never sleep to let a thing happen: pass the test's `Clock` where the code under test waits. A
  deadline that fails a stuck wait on the real library is a bound, not a sleep.
- Keep logic out of views, so it is tested without drawing one.
- Assert on what the code returns or reports first. Check a call on a fake only when the call is
  the behavior.
