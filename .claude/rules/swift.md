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
bind Swift too.

## Commands

```sh
crates/wartui-ffi/package/build.sh ios                     # the XCFramework and the generated Swift
crates/wartui-ffi/smoke/run.sh swift                       # the smoke program, end to end
cd crates/wartui-ffi/swift && xcodebuild test -scheme WartuiCore \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro'        # any simulator listed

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
- Leave no compiler warning. Fix it; do not silence it.
- Prefer `struct` and `enum`, and `let` over `var`. Use a `final class` only where identity is
  the point.
- Model a closed set as an `enum`, and match it with a `switch` that has no `default`, so a new
  case fails to compile.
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
- Shared mutable state lives in an `actor`. An actor is reentrant: assume nothing about its state
  across an `await`.
- State a synchronous callback touches, such as a binding callback's, sits in a `Mutex`
  (`Synchronization`).
- No GCD, `Thread`, `NSLock`, semaphore or Combine. The compiler proves data-race safety only for
  actors and tasks: state a queue guards needs `@unchecked Sendable`, which turns the proof off.
  A queue's block also has no parent task, so nothing owns or cancels it.
- Passing a queue to an Apple API that asks for one, such as `CBCentralManager(delegate:queue:)`,
  is fine. Dispatching this project's own work onto one is not.
- No `@unchecked Sendable`, `nonisolated(unsafe)` or `@preconcurrency` unless the plan names it.
- Turn a delegate's callbacks into an `AsyncStream`. Resume a continuation exactly once.
- Cancellation is cooperative: check for it in long work, and clean up in `defer`.
- The binding calls a phone's adapter on any thread. An adapter method returns at once and answers
  its request exactly once, cancelled or not (`crates/wartui-ffi/README.md` § "What a phone's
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
  error's kind, and the error goes to a `Logger` (`.claude/rules/operator-text.md`). No API key
  and no excluded SSID is logged, at any privacy level.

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
  library: Swift has no runtime reflection, so each one generates code and brings a dependency.
- Never sleep or wait on a real clock: pass the test's `Clock`.
- Keep logic out of views, so it is tested without drawing one.
- Assert on what the code returns or reports first. Check a call on a fake only when the call is
  the behavior.
