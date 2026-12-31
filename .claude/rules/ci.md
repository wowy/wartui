---
paths:
  - ".github/**"
---

# CI

What CI runs, and when.

## The bar

- **Every job names the kind of break only it catches**, in the comment above it. A job or a step
  whose breaks another one already catches goes.
- **A check for one past bug needs more than "it failed once".** It goes once the fix is held some
  other way: a dependency's floor, a type, or a test in the normal suite.
- **A pull request's job aims for under six minutes**, its caches missed included. One that runs
  longer is sped up or cut apart, or runs on `main` alone with the reason written here (#969).
- **Every job times out at 30 minutes.** That stops a hung job, not a slow one: a slow job finishes,
  so its step times are there to look into. In a job that reports its failure on `main`, each step
  that runs a test or boots a simulator has a shorter limit of its own: a step's limit fails the job,
  and the job's own only cancels it.

## What runs

CI mirrors the workspace split: host crates on every push and PR; each firmware only when something
it compiles changes, and `firmware/common` on a pull request when it, `wartui-proto` or a firmware's
`Cargo.toml` does. The P4 loader, the longest of them, builds on a pull request only when a loader
changes. CI runs `fmt` and `clippy` in each firmware directory, so a `wartui-proto` change that
reaches the firmware is checked there too. The host workflow's `cargo machete` job reads every manifest, the
firmware's included, on every push and PR. Its `Phone targets` job checks the portable crates for
Android and iOS on a pull request; `main` skips it, since the phone workflows build the same crates
there. Its `licenses` job writes the phone apps' Rust license notices, failing on a license nobody
has accepted. Its `mips` job packages the Pager's payload, which writes the Pager's Rust license
notices the same way, and on `main` it also builds `wartui` for that target.

The phone workflows are path-filtered, as the firmware ones are, and no label starts or skips them.
Each workflow's header lists its paths, and `gh workflow run <file> --ref <branch>` runs one by hand.
On `main` the first three also run for any crate the library compiles.

- `.github/workflows/android-app.yml` runs when the app, the Gradle project or the binding's code
  changes, in two jobs side by side. `Build` makes the debug APK and the release AAR, runs the JVM
  unit tests and uploads `wartui-android-<version>-<commit>-debug.apk`, unzipped so it installs as
  downloaded. `Emulator` runs the app's tests and the AAR's on one emulator.
- `.github/workflows/ios-app.yml` runs when the app, its scripts or the binding's code changes. It
  builds the app, its tests and the Swift package's, and off a pull request runs them in one
  simulator. It uploads no app: a build for a simulator is unsigned and installs nowhere else.
- `.github/workflows/bindings.yml` runs the binding's smoke tests when its code or what they build
  with changes. They alone run a radio driver written in Kotlin and in Swift, and an update from a
  release served on the machine.
- `.github/workflows/kotlin-format.yml` runs ktlint's check when the Kotlin or the Gradle project
  changes, the binding's smoke test included, and `.github/workflows/swift-format.yml` runs
  `swift format lint --strict` on a pull request that changes any Swift file.

A failure of the first three on `main` opens an issue named for the workflow, or comments on the one
already open (`.github/actions/report-main-failure`). So does a failure of the P4 loader or of the
`mips` job there, whose builds on a pull request leave something out. No pull request waits for those
runs, so nothing else says so. Close the issue once `main` passes.

Each app's job takes the generated binding from a cache keyed on what it is built from, so an
app-only change compiles no Rust (`.github/actions/android-binding`, `.github/actions/ios-binding`).
A job that has to build it builds only the library it runs: a simulator's in the iOS job, and on a
pull request one ABI in each Android job. No CI job builds the iOS library for a device; `Phone
targets` checks that target. CI renders no previews: `tools/android/previews.sh` and
`tools/ios/previews.sh` draw them locally.

The labeler's `bindings` label marks the binding's own code.
Each PR's one area label, for the release notes, comes from `tools/ci/area.py`, which weighs the
lines each area changed; the `CI scripts` job runs its tests. Each test job writes its suite's count
to the run's summary from JUnit XML, and fails when the suite ran no tests. CI runs the host suite
under cargo-nextest's `ci` profile (`.config/nextest.toml`); `cargo test --workspace` stays the
local command. The host's tests and its clippy are two jobs, `Test` and `Lint`: they share no
compiled code, so one after the other only adds up.

## Caches and runners

Every `setup-gradle` step sets `cache-cleanup: never`. With cleanup on, the dependency cache `main`
saves alternates between a full copy and one without hundreds of POM and module files. A run that
restores the stripped copy fetches them all again from Maven Central, which answers shared runners
with 429, and one failed request fails the build. Longer retries do not get past that limit: a run
that retried the same 429 five times over 30 s was refused each time.

Each of the Android app's jobs ends by deleting Kotlin's snapshots of our own modules from Gradle's
transforms cache (`.github/actions/gradle-drop-snapshots`). They differ on every run, and
`setup-gradle` saves a full copy of an entry, hundreds of megabytes, when anything in it changes.
Keep that step last. The transforms of libraries stay cached.

With cleanup off, a dependency bump leaves the old version in the dependency entry. When a job's
`gradle-dependencies` entry passes 600 MB, set `GRADLE_BUILD_ACTION_CACHE_KEY_PREFIX` to a new value
for that job, which starts its cache afresh at the price of one cold run. Read the sizes with
`gh api 'repos/wowy/wartui/actions/caches?sort=size_in_bytes'`.

The iOS app's job caches nothing of Xcode's. Its build directory differs on every run, so `main`
would save a full copy each time, as the Gradle snapshots did, and its only package is local, so
there is nothing to fetch. The binding's cache holds the XCFramework, the generated Swift and the
license notices, about 30 MB a copy, and no step prunes it. It does not hold
`ios/Config/Build.xcconfig`, which names the commit: the job runs `tools/ios/build-info.sh` itself
and fails when the app it built names another commit. It creates its simulator early and boots it
only after its builds (`.github/actions/ios-simulator`).

**The iOS tests run on `main` only.** On a pull request the job builds the app and every test and
runs none. A new simulator takes a minute or two to boot on a runner, and its first boot starts so
many of iOS's own processes that the runner's load average then stays above 400 for minutes. Every
step is slow under it, whatever it does: listing the simulator's processes took 92 s, and
`xcodebuild`'s search for destinations 139 s. The first test starts about five and a half minutes
after `bootstatus` returns. `xcodebuild` itself is not what waits, so no option of its own shortens
that. `gh workflow run ios-app.yml --ref <branch>` runs the tests for a branch.

One `xcodebuild` runs all three suites, so its own start is paid once. The app's build and the package's
each write an `.xctestrun` file, and `tools/ci/merge_xctestrun.py` makes them one. It also sets the
screen capture to screenshots. Under Xcode's default, a screen recording of each test, a UI test that
runs past 30 seconds after another fails: its taps and queries find nothing from then on, and it ends
with "Failed to terminate". The workflow's step gives the reason. The setting lives in that file or
in a scheme's test plan, and the project commits no scheme, so a local `xcodebuild test` records.

The `xcode-27` image selects Xcode 27.1, under which a UI test target cannot import Swift Testing.
The iOS app's job and the Swift format job set `DEVELOPER_DIR` to Xcode 27.3. The binding's cache
key names the Xcode that made it, so a move to another builds it afresh.

The phone workflows' Rust caches (`android-binding`, `ios-binding`, `smoke`) save a full new copy,
hundreds of megabytes, whenever `Cargo.lock` or the Rust toolchain changes. The last job of
`bindings.yml` on `main` keeps the newest copy of each and deletes the rest
(`tools/ci/prune_rust_caches.py`; without `--apply` it only prints). `rust-cache` prunes `target/`
by crate name, not version, so each copy also carries the old builds of every bumped crate. Past 800
MB the script deletes the newest copy too, and the next run on `main` that builds it saves a clean
one at the price of one cold build. A new cache in these workflows needs its name in the script's
`KEY`. `ios-binding`'s name ends in a hash of `build.sh`, which sets the iOS minimum the libraries
are built for: cargo does not track it, and `rust-cache` reads no `key` beside a `shared-key`.
