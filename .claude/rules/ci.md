---
paths:
  - ".github/**"
---

# CI

What CI runs, and when.

CI mirrors the workspace split: host crates on every push and PR; each firmware only when something
it compiles changes, and `firmware/common` when it, `wartui-proto` or a firmware's `Cargo.toml`
does. It runs `fmt` and `clippy` in each firmware directory, so a `wartui-proto` change that reaches
the firmware is checked there too. The host workflow's `cargo machete` job reads every manifest, the
firmware's included, on every push and PR. Its `Phone targets` job builds the portable crates for
Android and iOS, and its `licenses` job writes the phone apps' Rust license notices, failing on a
license nobody has accepted. Its `mips` job packages the Pager's payload, which writes the Pager's
Rust license notices the same way. The phone workflows are path-filtered, as the firmware ones are,
and no label starts or skips them: `.github/workflows/bindings.yml` (the binding's smoke tests, the
Swift package and its simulator test, the Android AAR and its emulator test) runs when the binding's
code or its build inputs change, and `.github/workflows/android-app.yml` (the app's build, unit
tests and emulator test) when the app, the Gradle project or the binding's code does. On `main` both
also run for any crate the library compiles. `.github/workflows/kotlin-format.yml` runs ktlint's
check when the Kotlin or the Gradle project changes, the binding's smoke test included. Each
workflow's header lists its paths, and `gh workflow run <file> --ref <branch>` runs one by hand. The
app's job takes the generated binding from a cache keyed on what it is built from, so an app-only
change compiles no Rust (`.github/actions/android-binding`). Each of its runs uploads the debug APK,
`wartui-android-<version>-<commit>-debug.apk`, unzipped so it installs as downloaded, and the
Compose previews (`wartui-app-previews`). The labeler's `bindings` label marks the binding's own
code. Each PR's one area label, for the release notes, comes from `tools/ci/area.py`, which weighs
the lines each area changed; the `CI scripts` job runs its tests. Each test job writes its suite's
count to the run's summary from JUnit XML, and fails when the suite ran no tests. CI runs the host
suite under cargo-nextest's `ci` profile (`.config/nextest.toml`); `cargo test --workspace` stays
the local command.

Every `setup-gradle` step sets `cache-cleanup: never`. With cleanup on, the dependency cache `main`
saves alternates between a full copy and one without hundreds of POM and module files. A run that
restores the stripped copy fetches them all again from Maven Central, which answers shared runners
with 429, and one failed request fails the build. Longer retries do not get past that limit: a run
that retried the same 429 five times over 30 s was refused each time.

The app's job ends by deleting Kotlin's snapshots of our own modules from Gradle's transforms cache.
They differ on every run, and `setup-gradle` saves a full copy of an entry, hundreds of megabytes,
when anything in it changes. Keep that step last. The transforms of libraries stay cached.

With cleanup off, a dependency bump leaves the old version in the dependency entry. When a job's
`gradle-dependencies` entry passes 600 MB, set `GRADLE_BUILD_ACTION_CACHE_KEY_PREFIX` to a new value
for that job, which starts its cache afresh at the price of one cold run. Read the sizes with
`gh api 'repos/wowy/wartui/actions/caches?sort=size_in_bytes'`.

The phone workflows' Rust caches (`android-binding`, `package-ios`, `smoke`) save a full new copy,
hundreds of megabytes, whenever `Cargo.lock` or the Rust toolchain changes. The last job of
`bindings.yml` on `main` keeps the newest copy of each and deletes the rest
(`tools/ci/prune_rust_caches.py`; without `--apply` it only prints). `rust-cache` prunes `target/` by
crate name, not version, so each copy also carries the old builds of every bumped crate. Past 800 MB
the script deletes the newest copy too, and the next run on `main` that builds it saves a clean one
at the price of one cold build. A new cache in these workflows needs its name in the script's `KEY`.
