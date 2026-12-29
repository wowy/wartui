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
crates/wartui-ffi/smoke/run.sh swift                       # the smoke program, end to end
(cd crates/wartui-ffi/swift && xcodebuild test -scheme WartuiCore \
  -destination 'platform=iOS Simulator,name=NAME')         # a simulator `xcrun simctl list devices` shows

git ls-files -co --exclude-standard '*.swift' | xargs swift format lint --strict   # the Swift's format
git ls-files -co --exclude-standard '*.swift' | xargs swift format --in-place      # fixes it
```

The format commands name files through git, so they skip what `.gitignore` covers: the generated
`WartuiCore.swift` and `.build/`. Both are build output. Never edit, format or commit them.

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
  options it ruled out.
- Follow Apple's Human Interface Guidelines:
  [Designing for iOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-ios)
  and
  [Designing for iPadOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-ipados).
- Keep the system's look: SF Symbols, semantic colors and materials, text styles that follow
  Dynamic Type, and the system's spacing. Standard controls carry Liquid Glass; draw no blur or
  chrome by hand.
- The AP and BLE counts are the glance values and stay big: a large text style with
  `.monospacedDigit()`, not digits drawn by hand.
- Adapt by size class, never by device idiom. An iPad window resizes and turns, and takes a
  keyboard and a pointer.
- Accessibility is part of done: VoiceOver labels, the accessibility text sizes, 44-point
  targets, and Reduce Motion.
- State uses Observation: `@Observable`, `@State`, `@Bindable` and `@Environment`. No
  `ObservableObject` or `@Published`.
- Keep a view small, and do no work in `body`. A component gets a `#Preview`.
- Text the operator reads lives in a String Catalog. The board is "the device", never "bridge",
  and a screen says what the operator sees, not which chip does it (AGENTS.md § Conventions).
- No line a screen shows takes an error's `localizedDescription`. A screen picks its line by the
  error's kind. The error's text goes to a `Logger` only where `.claude/rules/operator-text.md`
  allows: a settings error and a Keychain error log the step and the error's type, never its text.
  No API key and no excluded SSID is logged, at any privacy level.

## Design

The app is designed in Sketch. `.claude/rules/design.md` holds what both apps' documents share:
reaching Sketch, which side is the record, synthetic mock data and who writes. This app's rules:

- **The document** is "iOS App" (`03A6AA93-7BC3-4625-8C0C-32F96F8EB164`), in the Sketch workspace.
- **Every frame is built from the "Apple iOS 27 UI Kit" library**: its symbols, text styles and
  colors. Apple publishes it as the
  [iOS and iPadOS 27 UI Kit](https://www.sketch.com/s/04c24d8b-38fb-4afb-8836-36617e022f02). A
  plan names the SwiftUI element each symbol stands for, as § "UI" asks.
- **A frame never overrides § "UI".** A frame that draws its own control, color or type size
  where the system has one is a fault in the frame. Report it and build the native element.
- **iPhone and iPad are both targets, and iPadOS is designed, not scaled up.** A screen has an
  iPhone frame, and iPad frames at a regular and a compact width, since an iPad window resizes and
  § "UI" adapts by size class.
- **The iPad frames show what iPadOS adds**: the sidebar the tabs adapt into, a split view where a
  list has a detail, and both orientations.
- **The app icon** starts from Apple's
  [App Icon Template](https://sketch.com/s/a443d962-d989-4c5b-b1db-fb7fb3946995). The bear comes
  from `assets/DeadBearRacing/logo`.
- **Check a view against its frame** only when the plan names how to draw the view as an image.
  No command here draws a `#Preview` to a file. Without one, report the comparison as not made
  rather than judging a frame against the code by reading it.

## Tests

- Swift Testing (`import Testing`): `@Test`, `@Suite`, `#expect` and `#require`. XCTest is for
  XCUITest UI tests only.
- Name a test as a lowercase sentence in backticks, in the order `.claude/rules/rust.md` gives
  (component, action, when condition):
  `` @Test func `engine increments reboot counter when heartbeat counter decreases`() ``. Main
  code keeps ordinary names.
- Use `arguments:` when one behavior is checked over a table of inputs. Use separate tests when
  the behavior differs.
- Use `confirmation` for a callback that must arrive.
- Write a fake by hand, behind a protocol this project owns, at a boundary. Add no mocking
  library: Swift cannot make a conforming type at run time, so each one generates code and brings
  a dependency.
- Never sleep to let a thing happen: pass the test's `Clock` where the code under test waits. A
  deadline that fails a stuck wait on the real library is a bound, not a sleep.
- Keep logic out of views, so it is tested without drawing one.
- Assert on what the code returns or reports first. Check a call on a fake only when the call is
  the behavior.
