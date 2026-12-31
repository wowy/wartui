---
paths:
  - "android/**"
  - "crates/wartui-ffi/**"
  - "tools/android/**"
  - "**/*.kt"
  - "**/*.kts"
---

# Android and Kotlin standards

How the phone app and the binding's Kotlin are built and written. AGENTS.md § "Conventions" holds
the rules for prose, names and commits, which bind Kotlin too.

## Commands

```sh
crates/wartui-ffi/smoke/run.sh                             # both bindings, end to end
crates/wartui-ffi/package/build.sh [android|ios|all]       # the AAR and the Swift package
crates/wartui-ffi/package/build.sh android --abi arm64-v8a  # one phone's library, and no AAR; or x86_64
crates/wartui-ffi/package/licenses.sh OUT                  # the Rust crates' license notices the apps ship

cd android && ./gradlew :app:assembleDebug                  # the debug APK, signed with the committed key
cd android && ./gradlew :wartui-core:connectedAndroidTest   # on a running emulator: the AAR's test
cd android && ./gradlew :app:testDebugUnitTest              # the app's JVM tests
cd android && ./gradlew :app:connectedDebugAndroidTest      # on a running emulator: the app's test
cd android && ./gradlew ktlintCheck                         # the Kotlin's format; ktlintFormat fixes it
```

The Swift package's test and the Swift's format are in `.claude/rules/swift.md`.

The Android check compiles bundled SQLite, so it needs the NDK's API 33 clang,
`aarch64-linux-android33-clang`, in `CC_aarch64_linux_android` (and its `llvm-ar` in
`AR_aarch64_linux_android`). The AAR's build sources `tools/android/ndk.sh`, which finds the NDK
and sets all of that. The AAR's on-device test runs what `package/build.sh` placed
(`crates/wartui-ffi/README.md` § "Packaging"), and Gradle needs `ANDROID_HOME`.

See the phone app's Compose previews without a device, a PNG each, through the `android` CLI:

```sh
tools/android/previews.sh OUT_DIR
```

## One exception in the `gatt` package

`app`'s `gatt` package departs from the rules below in one way, on purpose: its tests use the
hand-written `Fakes.kt`, not Mockito. It is the scripted phone the adapter contract runs against,
and a mock cannot play a GATT conversation in order.

Do not copy it as a pattern, and do not convert it to Mockito unless the plan says to.

## Kotlin

- ktlint formats the code, on its defaults: `./gradlew ktlintFormat`. `android/.editorconfig`
  sets one rule, which lets a `@Composable` keep its PascalCase name. Add no other
  `.editorconfig` setting and no `@Suppress("ktlint:…")` unless the plan says to.
- ktlint formats the Kotlin on its defaults: `./gradlew ktlintFormat` in `android/`, which also
  reaches the binding's smoke test. Both `.editorconfig` files stop ktlint reading one from
  above the checkout. `crates/wartui-ffi/smoke/.editorconfig` sets no rule;
  `android/.editorconfig` sets one, under a `[*.{kt,kts}]` section: a `@Composable` keeps its
  PascalCase name (`ktlint_function_naming_ignore_when_annotated_with = Composable`).
- Prefer `val`, read-only collections and immutable data classes.
- No `!!` in main code. Put absence in the type and handle it.
- Model a closed set as a `sealed interface` or an `enum`, and match it with an exhaustive `when`
  that has no `else`, so a new case fails to compile.
- An expected failure is a typed value. An exception is a bug or an I/O fault. Catch the narrowest
  type, and never swallow `CancellationException`.
- Default to `private`, then `internal`.
- Keep Android out of the logic. Put the platform behind an interface, so the logic runs in a JVM
  unit test.
- KDoc says why a thing is shaped as it is, not what the code does.

## Concurrency

- Use coroutines and `Flow`. Start no thread or executor.
- Every coroutine runs in a scope that something owns and cancels. No `GlobalScope`, and no
  `runBlocking` in main code. One exception: `DataStoreSettingsStore`, since the binding
  calls a settings store synchronously and DataStore only suspends. No call to it is made on the
  main thread.
- Take dispatchers as constructor parameters. A suspend function is safe to call from the main
  thread: it moves its own blocking work with `withContext`.
- Cancellation is cooperative. Clean up in `finally`, and use `NonCancellable` only for cleanup
  that must finish.
- Hold state in a private `MutableStateFlow` and expose a read-only `StateFlow`.
- The binding calls a phone's adapter on any thread. An adapter method returns at once and answers
  its request exactly once, canceled or not (`crates/wartui-ffi/README.md` § "What a phone's
  adapter keeps to").

## UI

- Compose, with unidirectional data flow: state goes down, events come up.
- A ViewModel holds a screen's state as one immutable value in a `StateFlow`. It holds no
  `Context`, `View` or composable.
- Composables are stateless where they can be: hoist state, take a `modifier`, and do no work in
  composition. Side effects go in `LaunchedEffect` and its kin.
- Collect flows with the lifecycle (`collectAsStateWithLifecycle`).
- Inject through constructors, by hand. Add no DI framework unless the plan names one.
- Text the operator reads lives in string resources.

## The app's conventions

- **The kit.** `ui/kit` holds the app's look: its boxes, buttons, rows, counts and sheets. A screen
  composes kit pieces rather than styling Material components of its own. The kit builds without
  the binding: it has its own `Tone` and `Heat`, and a screen maps the core's onto them in one
  exhaustive `when`.
- **`AppCore` is the one boundary to the binding.** A ViewModel holds `AppCore`, and its tests
  mock `AppCore`, never the binding's types. Only `appcore`'s own tests mock `CoreHandle`.
- **Words.** Text the operator reads is a string resource. Text that carries the model's values
  is worded from what the binding gives, never worked out again in Kotlin. The board is "the
  device", never "bridge", and a screen says what the operator sees, not which chip does it
  (AGENTS.md § Conventions).
- **Previews.** A component gets `@Preview`s, and the kit's `Gallery` shows every kit piece.
  A preview is 411 dp wide, the Pixel 8's width at its default display size, unless it shows
  another width on purpose: 320 dp, the narrowest phone the app supports, or a chart drawn wide.
  Before reporting a UI change done, run `tools/android/previews.sh OUT_DIR` and look at the PNGs
  it changed.
- **The debug key.** `app/debug.keystore` signs every debug build, on purpose and in public, so
  each machine's APK updates another's. Never point a debug build at another key.

## Design

The app is designed in Sketch. `.claude/rules/design.md` holds what both apps' documents share:
reaching Sketch, which side is the record, synthetic mock data and who writes. This app's rules:

- **The document** is "Android App" (`4C91E7F8-470D-448A-8D50-B1C151E6E859`), in the Sketch
  workspace.
- **Three pages hold everything.** Tokens shows the color variables and text styles. Components,
  Sketch's own page for symbols, holds the kit's symbols and a frame for each kit preview. Screens
  holds each screen's frames. Make a page that is missing rather than drawing on another.
- **Names follow the code.** A symbol carries its kit piece's name (`NodeTile`, `BigCount`), a
  color variable its `WartuiColors` field (`ground`, `raised`), and a text style its `WartuiType`
  field (`glance`, `title`).
- **A screen's frame is built from Kit symbols**, as its composable is built from kit pieces. The
  "Material Design 3 UI Kit" library supplies the system's parts, the status and navigation bars
  and the keyboard, and the Material component a kit piece wraps, such as a sheet.
- **A frame is drawn at its preview's width**, the `widthDp` its `@Preview` sets: 411 dp for
  most, the Pixel 8's width. A screen also has a frame at 320 dp, the narrowest the previews draw.
- **Every preview has a frame, named as the preview is** (`ScanIdlePreview`), except one that sets
  `fontScale`. A font scale is the phone's setting, and its text sizes match no text style, so the
  previews alone guard it. The kit's whole-page frame is `Gallery`.
- **A preview a symbol cannot show is drawn as layers**, under the symbol's name:
  `ChannelBarsUsPreview` and `ChannelBarsWidePreview`, since the `ChannelBars` symbol holds one set
  of bars at one width.
- **Fonts.** Install JetBrains Mono (`app/src/main/res/font`) and Permanent Marker
  (`assets/DeadBearRacing/fonts`) on the Mac before drawing, or Sketch draws their text in
  another font.
- **Check a frame against the previews**: `get_screenshot` of the frame beside the PNG
  `tools/android/previews.sh` draws for the same piece or screen at the same width. Where no
  preview draws at a frame's width, say the frame went unchecked. Never compare across widths.
- **Three differences are the renderer's, not the frame's.** A PNG tints the first button or row
  that takes a tap, which holds the focus as it is drawn. A PNG rounds each size to whole pixels,
  so a long screen drifts a few dp by its foot. A PNG rounds each character's width too, so a
  paragraph may break a word earlier or later than its frame. Fix none of them in Sketch.

## Tests

- JUnit 5 (Jupiter) and its `Assertions`. Never JUnit 4.
- Prefer a JVM unit test under `src/test`. Use `src/androidTest` only for what needs a device.
- Name a test as a lowercase sentence in backticks, in the order `.claude/rules/rust.md` gives
  (component, action, when condition):
  `` fun `gatt status reads as disconnected when link ends`() ``. The compiler accepts such a
  name anywhere, but Kotlin's conventions keep it to tests: main code keeps ordinary names. Keep out the characters the JVM rejects in a name: `. ; : / \ [ ] < >`.

  A Kotlin test keeps the pattern but writes it as a lowercase sentence in backticks,
  `` fun `engine increments reboot counter when heartbeat counter decreases`() ``, a form
  Kotlin's coding conventions keep to tests. Main code keeps ordinary names.
- Use `@ParameterizedTest` when one behavior is checked over a table of inputs, with a named
  source (`@MethodSource`, `@EnumSource`, `@CsvSource`). Use separate tests when the behavior
  differs. The first one needs `junit-jupiter-params` added.
- Test coroutines with `runTest` and an injected `StandardTestDispatcher`, on virtual time. Never
  sleep or wait on a real clock. The first one needs `kotlinx-coroutines-test` added.
- Mock with Mockito, through `mockito-kotlin` (`mock<T>()`, `whenever`, `argumentCaptor`) and
  `@ExtendWith(MockitoExtension::class)`, whose strict stubs fail a stub no test uses. Write no
  fake by hand. The first mock needs `mockito-core`, `mockito-kotlin` and `mockito-junit-jupiter`
  added.
- Mock an interface this project owns, at a boundary. Never mock the class under test, a data
  class, or an Android type: build the value, or put the platform behind an interface.
- Assert on what the code returns or reports first. Verify a call only when the call is the
  behavior.
- Do not mock time. Coroutines run on virtual time.
