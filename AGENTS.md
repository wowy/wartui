# AGENTS.md

Guidance for coding agents working in this repository.

## What this is

wartui runs a wartui device, a wardriving rig of 10 or 14 Wi-Fi and Bluetooth scanners in one
box, from a terminal, a WiFi Pineapple Pager or a phone. The nodes are ESP32-C5s, wired over SPI
(the node bus) to the device's ESP32-P4, which a host reaches over USB or over Bluetooth through
the board's C6. `README.md` introduces it, and its § "Inside the device" says which chip goes
where.

Where the prose lives:

- `README.md` — the front door, and stays short. It also carries the full keyboard list.
- `crates/wartui/README.md` — the operator's manual: keys, node states, channels, GPS,
  troubleshooting. Read it before changing view or CLI behavior, and **keep it true
  when that behavior changes.**
- `android/README.md` — the phone app's manual: its tabs, permissions, basemap, pairing, the
  debug key, and how its captures leave the phone. **Keep it true when the app's behavior
  changes.**
- `firmware/*/README.md` — each firmware's own constraints, including the `esp-*` dependency
  set (`firmware/p4-radio/README.md`).
- `docs/node-bus.md` — the SPI bus between the P4 bridge and its nodes: pins, pin behavior and the
  messages its records carry.
- `docs/wardrive-esp.md` — the WardriveESP service the bridge offers a phone app: what it
  implements and how the fleet maps onto it. `docs/vendor/wardrive-esp/` holds the protocol
  document it is written from, unmodified, with its license and provenance. Never edit that copy.
- `docs/*-findings.md` — what each bench actually measured, and why several invariants
  below exist. `phase-N` are the fleet's, and the rest are named for what was measured.

Module-level `//!` docs carry the reasoning behind the invariants below. They are the
record; this file is the index.

## Commands

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --check
cargo machete                                              # unused dependencies, firmware included; CI runs it

cargo test -p wartui-core --test integration engine::      # one file's tests
cargo test -p wartui-core --test integration engine::engine_ignores_  # tests by name prefix

cargo run --release -- bench --db bench.db --fresh           # store I/O, sim-driven; see docs/store-io-findings.md

cargo check -p wartui-bridge -p wartui-core -p wartui-app -p wartui-ffi -p wartui-mobile --target aarch64-apple-ios
cargo check -p wartui-bridge -p wartui-core -p wartui-app -p wartui-ffi -p wartui-mobile --target aarch64-linux-android
cargo check -p wartui -p wartui-desktop -p wartui-usb --target aarch64-linux-android  # the terminal binary, for Termux

crates/wartui-ffi/smoke/run.sh                             # both bindings, end to end
crates/wartui-ffi/package/build.sh [android|ios|all]       # the AAR and the Swift package
crates/wartui-ffi/package/licenses.sh OUT                  # the Rust crates' license notices the apps ship
tools/termux/build.sh                                      # wartui for a phone's terminal; says how to install it
./clean.sh                                                 # cargo, ESP-IDF, Gradle and SwiftPM clean across the tree, and the sccache cache

cd android && ./gradlew :app:assembleDebug                  # the debug APK, signed with the committed key
cd android && ./gradlew :wartui-core:connectedAndroidTest   # on a running emulator: the AAR's test
cd android && ./gradlew :app:testDebugUnitTest              # the app's JVM tests
cd android && ./gradlew :app:connectedDebugAndroidTest      # on a running emulator: the app's test
cd android && ./gradlew ktlintCheck                         # the Kotlin's format; ktlintFormat fixes it
cd crates/wartui-ffi/swift && xcodebuild test -scheme WartuiCore \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro'        # any simulator listed
```

A bare cargo command covers only `wartui`, the workspace's `default-members`. Pass `--workspace`
or `-p` to reach the other crates.

The Android check compiles bundled SQLite, so it needs the NDK's API 33 clang,
`aarch64-linux-android33-clang`, in `CC_aarch64_linux_android` (and its `llvm-ar` in
`AR_aarch64_linux_android`). The AAR's build and `tools/termux/build.sh` share
`tools/android/ndk.sh`, which finds the NDK and sets all of that. The AAR's on-device test runs
what `package/build.sh` placed (`crates/wartui-ffi/README.md` § "Packaging"), and Gradle needs
`ANDROID_HOME`.

Run it without hardware — the simulator runs a fake fleet on a fake clock:

```sh
cargo run -- --sim 3 --lat 37.7749 --lon -122.4194
cargo run -- ports | status | sniff        # with a device plugged in
cargo run -- --log-file wartui.log run     # the only way to see transport logs
```

See the Pager's screens without a Pager, a PNG each, drawn from the test fixtures:

```sh
cargo run -p wartui-pager --example render -- OUT_DIR
```

See the phone app's Compose previews without a device, a PNG each, through the `android` CLI:

```sh
tools/android/previews.sh OUT_DIR
```

Build the Pager's payload, `dist/wartui-pager-payload-<version>.tar.gz`
(`crates/wartui-pager/README.md` § "Installing"):

```sh
cargo +nightly zigbuild --release -Z build-std=std,panic_abort \
  --target mipsel-unknown-linux-musl -p wartui-pager
tools/pager/package.sh target/mipsel-unknown-linux-musl/release/wartui-pager dist
```

See what the view draws without a terminal: `tools/render.py --cols 120 --rows 30` runs the
binary on a pty and prints the screen as text, `--keys jc` presses keys first, and `--device`
points it at the boards attached rather than the simulator. `README.md` § "Suggested tools" says
when to reach for it over the `TestBackend` tests in `crates/wartui/src/tui/`.

Refer to nodes by their slot label (`N7`), which is printed under each node's USB-C port. Use the last two
octets only for devices and USB-attached boards; `wartui ports` names each attached board by its
address, and `crates/wartui/README.md` § "Telling the boards apart" says why that works.

**Never upload to WDGWars or WiGLE without asking the user directly first, every time.** That
covers `wartui upload`, with or without `--yes` or `--to`, the phone binding's
`PreparedUpload::send` run against the real sites, and any request to either site's upload
endpoints (`wdgwars.pl`, `api.wigle.net`), such as curl. An upload publishes to the user's profile
and cannot be taken back. Approval for one upload, or for one site, is not approval for the next.
Tests use a local listener, never the real sites.

Each firmware, and `firmware/common` beside them, is a **separate workspace**
(`exclude = ["firmware"]`): different target, own toolchain pin, own lockfile. `cargo test --workspace` never touches them.

```sh
cd firmware/node
cargo fmt --all -- --check                    # its own workspace, so the root `cargo fmt` misses it
cargo clippy --release

cd firmware/p4-radio                          # the C6 half of the P4 split bridge
cargo fmt --all -- --check
cargo clippy --release

cd firmware/p4-bridge                         # the P4 half, own target
cargo fmt --all -- --check
cargo clippy --release

cd firmware/c6-loader                         # the C6's first flash, over ESP-Hosted
cargo fmt --all -- --check
cargo clippy --release
cargo clippy --release --features rehearse

cd firmware/radio-image                       # builds p4-radio for both images that carry it
cargo fmt --all -- --check
cargo clippy

firmware/p4-c6-loader/build.sh                # ESP-IDF C, no cargo: needs ESP-IDF v5.5.4 exported

cd firmware/common                            # a firmware's clippy does not lint it
cargo fmt --all -- --check                    # then each firmware's combination:
cargo clippy --release --features esp32c5         # node
cargo clippy --release --features esp32c6         # P4 bridge's radio
cargo clippy --release --features esp32p4,gps --target riscv32imafc-unknown-none-elf  # P4 bridge
```

A change to the node's radio start-up, `src/ble.rs` or an `esp-*` version also needs the fleet
check in `firmware/node/README.md` § "Bench check", which no CI job can run.

CI mirrors the workspace split: host crates on every push and PR; each firmware only when something
it compiles changes, and `firmware/common` when it, `wartui-proto` or a firmware's `Cargo.toml`
does. It runs `fmt` and `clippy` in each firmware directory, so a `wartui-proto` change that reaches
the firmware is checked there too. The host workflow's `cargo machete` job reads every manifest, the
firmware's included, on every push and PR. Its `Kotlin format` job runs ktlint's check then too,
its `Phone targets` job builds the portable crates for Android and iOS, and its `licenses` job
writes the phone apps' Rust license notices, failing on a license nobody has accepted. The phone
workflows are path-filtered, as the firmware ones are, and no label starts or skips them:
`.github/workflows/bindings.yml` (the binding's smoke tests, the Swift package and its simulator
test, the Android AAR and its emulator test) runs when the binding's code or its build inputs
change, and `.github/workflows/android-app.yml` (the app's build, unit tests and emulator test) when
the app, the Gradle project or the binding's code does. On `main` both also run for any crate the
library compiles. Each workflow's header lists its paths, and
`gh workflow run <file> --ref <branch>` runs one by hand. The app's job takes the generated binding
from a cache keyed on what it is built from, so an app-only change compiles no Rust
(`.github/actions/android-binding`). Each of its runs uploads the debug APK,
`wartui-android-<version>-<commit>-debug.apk`, unzipped so it installs as downloaded, and the
Compose previews (`wartui-app-previews`). The labeler's `bindings`, `android-app` and `ios-app` labels
mark the same files, for the release notes. Each test job writes its suite's count to the run's
summary from JUnit XML, and fails when the suite ran no tests. CI runs the host suite under
cargo-nextest's `ci` profile (`.config/nextest.toml`); `cargo test --workspace` stays the local
command.

## Releasing

A pushed `v*` tag runs `.github/workflows/release.yml`, which builds the firmware images, the host
binaries, the Pager payload and the Android app's debug APK (`wartui-android-<tag>-debug.apk`),
and creates the release.

1. The release PR bumps `[workspace.package] version` in the root `Cargo.toml`, and `cargo check`
   updates `Cargo.lock` to match. `wartui-proto` keeps a version of its own, not the workspace's:
   the firmware lockfiles pin it, and a bump would break their `--locked` release builds. Label
   the PR `skip-changelog`. The lock's change runs the phone workflows on it.
2. Before pushing `vX.Y.Z-rc.N`, check that `main`'s CI, Bindings and Android app included, is
   green on the commit being tagged. A cancelled run counts as not green; dispatch another with
   `gh workflow run <file> --ref main`. Then push `vX.Y.Z-rc.N` for a dry run, which
   publishes a pre-release: a draft's assets are not served at the URL a release binary fetches
   from. On the bench, check that the rc binary's `flash-nodes`, `update-nodes` and
   `update-device` fetch the rc's own assets. The rc stays as a pre-release: it is history, and
   `verify` skips `*-*` tags when it finds the previous release, so a kept rc is never a final
   release's base.
3. Push `vX.Y.Z`, review the draft and publish it.

A final release's notes are generated from the PRs merged since the previous final release,
grouped by the area labels `.github/workflows/labeler.yml` applies from `.github/labeler.yml`, in
the order `.github/release.yml` sets. The release job generates them when it runs, so fix a PR's
labels before pushing the tag. The labeler skips fork and Dependabot PRs, so label a fork PR's area
by hand before the tag. The release PR itself carries `skip-changelog`.

The node and bridge versions are bumped by the PRs that change them, never at release time. The
workflow's `verify` job fails a release when anything the node image builds from
(`firmware/node`, `firmware/common`, `crates/wartui-proto`) changed since the previous release and
the node version is not higher, and warns the same way for the bridge. Markdown files do not
count. The asset names in `release.yml` match the
constants in `crates/wartui-app/src/update/release.rs`, `crates/wartui/src/flash/mod.rs`,
`flash/p4.rs` and `flash/setup.rs`; change them together.

## Architecture

Eleven host crates, strictly layered, the binding's generator beside them, and firmware that shares
the bottom one and a crate of its own.

- **`crates/wartui-proto`** — `no_std`, allocation-free wire formats and the parsing that goes
  with them: `bus` (the SPI transfers between a P4 bridge and its nodes, their acknowledgment, the
  slots, and the messages a node and the P4 exchange), `carrier` (the carrier board's I/O expander
  as the P4 reads it at boot, and the watches for a lost or dipped node supply), `fan` (the carrier's lid fan: its duty, PWM wave and tach reading),
  `settings` (the records the P4 keeps its fan duty, channel pool, `wardrive esp` setting, SD log
  setting, planner, sparse node count and SD speed in), `bonds` (the Bluetooth bonds the P4 keeps for its
  C6, and their records),
  `host_owner` (who holds the P4's host queue: USB, a Bluetooth central, a phone or no one), `crc`,
  `beacon`, `hci`, `dedup`, `link` (the host link's frames and messages, their frozen core, the
  hand-laid `Ready`, and what the bridge firmware's version means), `radio_link` (the UART packets
  between the P4 and its C6, and their frozen core), `ble` (the GATT identity of the C6's Bluetooth host link, the id a host
  finds a bridge by, the address its set advertises from, and the rest of the phones' set after a
  silent central),
  `wardrive_esp` (the WardriveESP protocol a phone app reads the bridge in: its frames, commands,
  lines and session), `mac` (the `Mac` type and its text form), `plan` (channel pools, and the
  `Dealer` trait with its two deals, even and weighted, that cut a set of channels), `fleet` (the
  P4's fleet planner: membership, the
  cut, the Bluetooth pick and the records that tell each node), `node` (a node's timings and
  sweep cursor), `pending` (the buffers sightings wait in on a node), `sd` (the FAT32 layout the
  P4 formats its microSD card with, and the reading of a card it did not format; `sd::log`, the
  log's records, `COBS(kind | uptime_ms | payload | crc32) 0x00` in eight kinds;
  `sd::append`, the sans-IO append-only FAT32 writer and its named delete, tested against `fatfs`
  with a power-cut replay; and `sd::read`, the sans-IO reader that lists and reads the log's files
  for a host and writes nothing),
  `ota` (the update receiver a node and both halves of the P4 bridge share, `ota::trial`, the
  record of an image on trial, and `ota::image`, the digest that names an image), and `tsens`
  (each chip's eFuse temperature calibration, applied, and the P4's sensor's code, converted).
  Compiled into *both* the host and the firmware by path dependency, which is the only thing
  keeping the ends in step — and the reason a node's parsers are testable with
  `cargo test --workspace` rather than a reflash, and the P4's planner testable without one.
- **`crates/wartui-bridge`** — host side of the link. Everything above talks to a `LinkHandle`
  and cannot tell a real bridge, over USB (`serial`) or Bluetooth (`ble`), from the fake
  fleet (`sim`). The two transports differ only where their links do; what a connection admits
  from the bridge's stream, and whether its last `Ready` was readable, is one rule both read
  through (`gate`), and the handle's sends refuse an incompatible bridge all but the frozen
  messages (`src/lib.rs`); both take a bridge's name (`spec`) and write host frames (`wire`) the
  same way (`src/lib.rs` `//!`). `wartui`'s
  `main.rs::open` is the one place a link is picked. It also owns what the OS says a serial port
  is (`ports`) and the judgments made on that, so anything else that opens a device shares one
  description. Both transports are generic over the byte pipes in `pipe` (`pipe::Ports`,
  `pipe::Radio`), whose adapters are `wartui-desktop`'s, `wartui-usb`'s, `wartui-central`'s and
  `wartui-ffi`'s. A Bluetooth stack that pairs on request is a `pairer::Pairer`: BlueZ in
  `wartui-desktop`, and `wartui-central`'s `CentralRadio`.
- **`crates/wartui-core`** — the headless half. Draws nothing, parses no arguments, and opens no
  serial port. It reads the host's health through an injected `health::HealthReader`, and a host
  GPS receiver's reader drives its `gps::Gps` from outside the crate. It keeps the bridge
  receiver's navigation database between runs and writes it back at the receiver's power-up
  (`aid`, `engine/aid.rs`), through a directory the runtime alone opens.
- **`crates/wartui-app`** — the headless app layer a phone binds to, and the TUI too: `settings`
  (the schema of `wartui.toml` and its rules, the `SettingsStore` seam, `Split`, which keeps the API
  keys in a `SecretStore`, `Settings`, the one path that saves them, with a capture running or none,
  and `settings::form`, the settings screen's rules, its seeds, steps, locks and edit, which every
  screen drawn in Rust shares) and `session` (assembles and runs a capture for `run`, `bench` and a
  phone alike, follows it, saving the bridge and the link and asking for the bridge receiver's sky
  lists whether or not a view draws, and gives the link back, open, when it stops) and `watch` (a
  session with no capture: a bridge and its nodes shown before a scan starts, with no file created,
  a scan found running stopped once per connection, and the link given back, open) and `ops` (what a
  front end asks a bridge outside a capture: the wait for its `Ready`, a status read, a setting sent
  and read back, the pairing window, the bonds cleared, a power-cycle, every node
  restarted in turn, a format, the SD log's files
  listed, read through a window of requests and deleted, the scan started, a Bluetooth pairing made
  over a `Pairer` and proved over the link (`ops/pair.rs`), and the link parked between captures,
  read so nothing backs up; typed, handing each fault the bridge reports to the caller, and refusing
  an incompatible bridge alike) and `view` (what a fleet view shows of a
  snapshot, decided once as plain data: the faults and their order, an incompatible bridge first,
  the notes, a bridge a minor apart among them, each node's state, the planner, the receiver and a
  phone's location feed, the settings in force and the bridge's answers to a power-cycle and a
  format) and `export` (a capture written as a WiGLE CSV, and what a report calls its nodes) and
  `upload` (a capture sent to WDGWars and WiGLE: each site's body and cutoff, the operator's
  consent, the send and the job followed, and `upload::batch`, one capture or every capture's new
  rows taken from prepare to each site's outcome: one prepare at a time, the ticketed confirm,
  cancel and stop) and `update` (the nodes and the bridge updated over the link: the app-only
  images and their checks, a release's image fetched against its `SHA256SUMS`, the node plan and
  its fleets, the nodes restarted in turn after them, and the bridge's update, stopped with `Abort` while it sends and read from `Ready`
  across its reboot) and
  `position` (the position chain's tiers in their order, and whether the scan waits for a fix, for a
  desktop and a phone alike) and `capture` (what a capture is named, the captures in a
  directory, newest first, as rows of size, start, last upload per site, test data and exports,
  their deletion with their exports, and one written as a WiGLE CSV). It words nothing for the
  operator, and names no desktop I/O and no terminal.
- **`crates/wartui-mobile`** — the app core the Android and iOS apps share, over `wartui-app`:
  `flow` (the stages from no bridge to a capture's summary, and the pure step from a stage and an
  event to a stage and its effects), `app` (`App`, the one task that holds the link, the watch or
  the capture, runs the effects and publishes a numbered `AppModel` on each change; the only module
  that spawns, runs the Captures tab's one export, delete, share or upload at a time, and spawns
  the map's follower beside its task), `map` (the Map tab's model, and the follower's body: the
  capture shown read through `wartui_core::trail`, streamed by `App::next_trail` as deltas named
  by epoch and rev), `scan`
  (the Scan tab's model, built purely from the stage and the `View`), `device` (the Device tab's
  model: finding and connecting a device, one problem named by its cause with a remedy, and the
  device, node and receiver cards, built purely), `captures` (the Captures tab's cards, what each
  locks and why, and an upload's model worded from the batch's stage), `scan_budget` (the phone's
  radio held to four scan starts per 30 s, through `pipe::Radio::scan_slot`), `link`
  (a link opened over the phone's radio or the simulator, and the wait for the bridge in rounds),
  the intents a tap sends, a model per tab, and `wording`, the phone's words for what the `View`
  carries, in the terminal's terms, each `match` naming every variant so a new fault fails to
  compile there until it is worded. It names no UniFFI, which CI checks
  (`.github/workflows/wartui.yml`), so the binding stays the one crate that does.
- **`crates/wartui-desktop`** — what only a desktop does, under those seams:
  `serial::SerialPorts` (`pipe::Ports`) on `serialport`, `gps` (the puck reader thread and its
  search, which feed a core `Gps`) and `discover` (which ports the search listens to and what
  counts as a receiver), `radio::BleRadio` on btleplug, `bluez` (BlueZ's pairing calls, and the
  `Pairer` over them that `wartui bluetooth pair` runs the flow on), `health` (the Raspberry Pi
  reader), `config` (the `wartui.toml` file, the desktop's `SettingsStore`, and `state_dir`, where a
  front end keeps fetched images and the GPS receiver's saved databases), `clock` (whether the
  host's clock may be given to the GPS receiver), `log` (the `--log-file` a front end writes,
  and its cap on ureq-proto's lines) and `Terminate` (the stop signals a front end exits cleanly
  on: `SIGTERM`, `SIGHUP` and `SIGINT`). It is the only host crate that names
  `serialport`, `btleplug`, `dbus` or `libc`, so `wartui-bridge`, `wartui-core`,
  `wartui-app`, `wartui-mobile` and `wartui-ffi` compile for a phone. CI checks on every PR that
  none of the five depends on those crates or on `wartui-central`'s Bluetooth stack, and builds all
  five for `aarch64-linux-android` and `aarch64-apple-ios` (`.github/workflows/wartui.yml`). On
  Android, where `wartui` runs in a terminal such as Termux, its `radio` is a stub that refuses
  every call: a terminal there has no Bluetooth of its own.
- **`crates/wartui-usb`** — the USB devices wartui drives itself over usbfs, in two halves.
  `FdPorts` (`pipe::Ports`) is a userspace CDC-ACM driver for the bridge's CH343 over a USB
  descriptor the OS handed over, for a host with no serial ports of its own: a terminal on Android
  under `termux-usb` (`wartui --usb-fd`, `tools/termux/wartui-usb`). `UsbHci`, on Linux alone, is a
  `bt_hci_transport::Transport` over a Bluetooth adapter taken from the kernel's driver, with a
  MediaTek controller's power on and off, for the WiFi Pineapple Pager, whose btusb carries no data
  (`docs/pager-findings.md`). `wartui-pager` runs on it; `examples/hci_check.rs` is its bench check.
  `hci` and `mtk` hold what the adapter's bytes mean, tested on every host. It is the only host
  crate that names `nusb`, which the root `Cargo.toml` patches for 32-bit MIPS, and it holds one
  `unsafe`, the descriptor's adoption (`src/fd.rs`, `adopt_vetted`), behind `adopt`'s check that the
  number names a usbfs node.
- **`crates/wartui-central`** — a Bluetooth central of wartui's own, for the same Pager: TrouBLE as
  a GATT central over any `bt_hci_transport::Transport`, on a thread of its own, behind
  `pipe::Radio` (`CentralRadio`), so `wartui-bridge`'s `ble` driver runs on it unchanged. It pairs
  (`CentralRadio::pair`, and as a `Pairer`) and keeps the bonds in a file its caller names
  (`BondStore`). Its tests join it to a TrouBLE peripheral over two virtual controllers
  (`tests/support`). It is the only host crate that names `trouble-host`, and no phone crate depends
  on it. `wartui-pager` runs on it over `UsbHci`, as its bench check does, `examples/link.rs`.
- **`crates/wartui-ffi`** — the library a phone app loads: `wartui-app` and `wartui-mobile` through
  UniFFI, for Kotlin and Swift. `App` (`src/app.rs`) is the app core, which a phone app drives with
  intents and draws from its models. The crate and its generator are the only crates that name
  UniFFI: the app's types stay free of it and cross as remote declarations here, which repeat each
  field list, so a field added on one side only fails to compile. It holds no hand-written
  `unsafe`. Everything it spawns runs on its one tokio runtime, and no exported function blocks on
  it. A call into the phone's code returns at once and fails as a value, so the phone's Bluetooth
  stack answers each request later, by its id (`src/radio.rs`, an adapter under `pipe::Radio`'s
  contract). `smoke/run.sh` runs a capture through the generated Kotlin and Swift
  (`crates/wartui-ffi/README.md`). `package/build.sh` makes what an app depends on, an Android AAR
  (`:wartui-core`, in the Gradle project at the repository's `android/`) and the Swift package in
  `swift/` over an XCFramework, each with a test that runs on an emulator or a simulator. Nothing
  generated is committed.
- **`crates/wartui-bindgen`** — `uniffi-bindgen`, the generator that makes the binding's Kotlin and
  Swift, on `wartui-ffi`'s `uniffi`. It reads the built library and `uniffi.toml`, so it depends on
  nothing of the binding's, and building it for the host compiles none of that stack.
- **`crates/wartui`** — clap CLI (`run`/`export`/`analyze`/`upload`/`sniff`/`status`/`reset`/
  `power-cycle`/`fan`/`channels`/`sd`/`sd-log`/`scan`/`ports`/`flash-nodes`/`update-device`/
  `update-nodes`/`bluetooth`) and the ratatui view. `sd log [on|off]` reads or sets the SD log,
  `sd files [pull|delete]` lists, copies and deletes its files over the link, and
  `sd-log <PATH>... [--verbose]` prints its files as text. On Android it runs in Termux, over
  `--usb-fd`, with no Bluetooth (`crates/wartui/README.md` § "Android, in Termux"). CI checks on
  every PR that `wartui`, on every target, depends on none of `wartui-ffi`, `wartui-mobile` and
  UniFFI (`.github/workflows/wartui.yml`).
- **`crates/wartui-pager`** — the front end for the WiFi Pineapple Pager: a library and the
  `wartui-pager` binary, which draws `wartui_app::view::View` on the Pager's 480×222 screen with
  `pagerctl` and is steered with its buttons, over USB or Bluetooth or against the simulator
  (`--sim N`), and run on the device by `payload/payload.sh`.
  `screen` lays out each screen as plain data and `ui` moves between them, both pure; `steer` does
  what a button asks of the capture through its `Controls`; `capture` starts and stops it, in
  `/root/loot/wartui`, and reads a GPS receiver on the USB-A port; `pineapd` moves Hak5's `pineapd`
  off that port for a capture, uncommitted; `adapter` borrows the Pager's Bluetooth adapter from
  Hak5's `blue5` and the kernel, through a helper process that gives it back, and changes the Pager
  through the same seam as `pineapd`, `shell`; `pairing` runs the app's pairing flow on it; `lights`
  turns the view into the status LED and the vibration motor; `awake` keeps the screen on as
  `[pager] screen` says, from launch, by waking Hak5's daemon over its socket, its rules pure and
  its backlight behind `Panel`;
  `device` gives the `Pager` to a paint thread and reads its buttons on another; `wording` is its
  own, in
  the TUI's terms and the atlas's characters; `captures` runs an export on its own thread and
  words its page, over `wartui_app::capture`, and `upload` sends the loot's captures to WDGWars and
  WiGLE: it runs `wartui_app::upload::batch`'s jobs on threads that report to the loop, and words
  the batch's stage. Its font is an embedded atlas that `tools/pager/fonts.sh` builds. It names no `libc`, `ratatui`, `crossterm` or `clap`, which CI
  checks for 32-bit MIPS (`.github/workflows/wartui.yml`).
- **`android/`** — the Gradle root. `:wartui-core` is the AAR over the generated binding, with
  its emulator test. `:app` is the phone app, `racing.deadbear.wartui`. Package `appcore` is its
  one boundary to the binding: `AppCore`, the seam its ViewModels hold, over `CoreHandle`, the
  binding's `WartuiApp` as an interface, whose numbered models `ModelRepository` follows into a
  `StateFlow`; `WartuiApplication` builds them once per process. `ui/shell` is the five-tab shell,
  `ui/scan` the Scan tab, `ui/device` the Device tab (finding and connecting a device, its card,
  its nodes and its receiver, and a debug build's simulator), `ui/map` the Map tab (the trail the
  core streams, followed by `TrailFollower`, held by `MapViewModel` and drawn by `MapBinder` onto a
  `MapSurface`, whose one implementation, `MapLibreSurface`, is the only UI code that names
  MapLibre; its street tiles come from OpenFreeMap through an OkHttp client whose `wartui-map`
  log line names each request's kind and host, never its tile), `ui/settings` the Settings tab (the
  phone's and the device's settings, the map page, the API keys, the excluded SSIDs and the
  licenses: `res/raw/licenses.txt`, kept by hand, then the Rust crates' notices the AAR carries as
  an asset (`crates/wartui-ffi/package/licenses.sh`), in a lazy list),
  `ui/captures` the Captures tab (each capture's card, its export, share, save, delete and upload,
  whose yes is the upload sheet's UPLOAD alone); the app's emulator tests run a simulated scan by
  touch (`AppScanTest`), then list, export and delete its capture (`AppCapturesTest`), never
  uploading, load the Map tab's grid style (`MapTabTest`), type in the Settings pages' fields
  (`SettingsFieldsTest`), and swipe, press back and tap outside the kit's bottom sheet, which
  refuses all three while undismissable and takes them after, and opens whole, with no half-open
  stop (`WartuiSheetTest`).
  Package `gatt`'s `GattDriver` is Android's Bluetooth as the binding's `RadioDriver`, which
  `WartuiApplication` starts the core with, its work on one coroutine queue (`CoroutineSerial`).
  It meets Android only through `gatt/Stack.kt`, so its tests run the adapter contract against a
  scripted phone (`GattDriverTest`, `Fakes.kt`). Package `platform/permissions` is the permission
  gate a ViewModel asks, its rules over a platform interface the project owns, and the system's
  own screens. Its `LocationPrompter` asks for location only on an operator's action that needs
  it (Start, Start without a fix, opening the Map tab, and the Scan tab's remedy), never at
  launch and never on a model change: a remembered device connects at launch and wants location
  with nobody having acted. Connect asks for Bluetooth only. The other adapters the core starts
  with each sit behind an interface the project owns, so their rules run in JVM tests:
  `platform/location` (`LocationPump` feeds `LocationFeed` from the platform's `FUSED_PROVIDER`,
  GPS where a phone has none, with no Google Play services library), `platform/store`
  (`wartui.toml` in a file, the API keys sealed by a Keystore key, and `SettingsGate`, which
  starts no core over settings that do not open) and `platform/health` (the battery, into
  `HealthFeed`). `platform/files` takes a capture's files off the phone: the share sheet over the
  `FileProvider`, and the Storage Access Framework's pickers for Save to, so the app asks for no
  storage permission. `platform/prefs` keeps the phone's own preferences, which Rust never stores,
  in DataStore, and sends the core the operator's units. `platform/map` keeps MapLibre's tile
  cache in step with them: the cache holds the streets the map has shown, up to the operator's
  choice of 50, 100 or 200 MB (100 by default), and `MapPrefsWatch` sets that size and MapLibre's
  error lines, a switch off by default, and deletes the cache whenever "streets on the map" is
  off; the Map tab deletes it again each time its grid style loads, after any street tile still
  in flight. The Settings tab's map page holds those settings and a button that clears the cache.
  None of them sets MapLibre up: they wait for a map or a clear to.
  Package `service` keeps a capture alive with the screen off: a foreground service that follows
  `wants.keepAlive`, its types worked out from the grants held, with the capture's notification
  and a partial wake lock, and the buzz when the link to the device drops during a capture. The
  service holds no capture state, and its rules run in JVM tests behind interfaces the project
  owns. The phases of #511 bring the rest of the app. `:app` signs every debug build with the
  committed `app/debug.keystore`, Android's public debug credentials, so a debug APK from any
  machine or from CI updates the last in place (`android/README.md`).
- **`assets/DeadBearRacing`** — Dead Bear Racing's brand files, the bear logo and the wordmark
  font, outside the MIT license (`NOTICE.md`). The app's `BrandResources` task copies the ones it
  uses into its generated resources byte for byte, so `android/` keeps no copy.
- **`firmware/p4-bridge`** — the bridge, on the P4 of a Waveshare ESP32-P4-WIFI6: COBS framing over
  a DMA UART to the host, through the board's CH343, the node bus's two SPI controllers, and a FIFO
  UART with RTS/CTS to its C6. It plans the fleet, so a board scans with no host attached: it
  reads heartbeats, decides what every node scans and sends every `Assign` and `Stop`
  (`src/fleet.rs`). The planner itself is `wartui_proto::fleet`, because a fix in firmware costs
  a reflash and a fix there is tested with `cargo test --workspace` first. It forwards every node
  record to the host, heartbeats included. It reads heartbeats, and sighting batches while a phone
  is linked, and no other kind. Its image carries the C6's, and
  updates it. It caches a node image in PSRAM for `wartui update-nodes`, and builds
  `UpdateChunk`s from it, a layout in the bus's frozen core (`src/cache.rs`). On a carrier it
  powers the nodes one after another, and restarts them all so when they may have started together
  (`src/carrier.rs`), and drives the lid fan (`src/fan.rs`). It keeps the fan's duty, the channel pool, the `wardrive
  esp` setting, the SD log setting (`L`), the planner and its sparse node count, and the SD
  speed (`C`) in the `nvs` partition, the settings the bridge rather than the host holds
  (`src/settings.rs`); the scan mode is kept nowhere, so it boots stopped. A bonded central over
  Bluetooth, through the C6, can be its host instead of USB (`src/ble.rs`): it keeps the C6's
  bonds in `nvs` too (`src/bonds.rs`), and the host bulk ring in PSRAM, past the node image cache.
  With `wardrive esp` on, a phone on the C6's WardriveESP service can hold the queue instead: the
  P4 runs its session, scans for it and sends it text lines (`src/wardrive_esp.rs`). It reports
  the board's microSD card in `Status` and formats it FAT32 on a host's `FormatSd` (`src/sd.rs`),
  the layout `wartui_proto::sd`'s. It logs its diagnostics to the card (`src/sd_log.rs`, and the
  writer in `src/sd.rs`), from a ring in PSRAM past the host bulk ring. The log keeps every node
  heartbeat and panic record it forwards, and each file opens with the P4's own last panic,
  which the first host it announces to also hears (`src/sd_log.rs`). It lists, reads and deletes
  the log's files for a host, between the writer's tasks (`src/sd.rs`).
  Every `Status` carries the bridge's own health: the P4's die temperature, read from its
  temperature sensor (`src/tsens.rs`), and the C6's latest die temperature, rail and heap.
- **`firmware/p4-radio`** — the board's C6, behind a DMA UART: its hello, its status, its health
  every 10 s and its updates.
  It runs the Bluetooth host link, a TrouBLE GATT peripheral that only a bonded central reaches
  (`src/ble.rs`), and beside it the open WardriveESP service, which it frames for a phone while
  the P4 admits one. Each service advertises as its own set.
- **`firmware/node`** — the nodes. Sniffs rather than scans, so it never transmits while looking,
  and owns the channel (`firmware/node/README.md` § "What it does differently"). Hops from one
  assigned channel to the next, reporting each dwell over the node bus, and idles servicing the
  bus when it holds no assignment: from boot, and after a `Stop`. The P4 sends both. The node
  given the Bluetooth scan sniffs nothing and runs one scan after another, back to back. Same rule
  as the bridge: the logic lives in `wartui-proto`, and this crate is the conversation with the
  radio and the bus.
- **`firmware/c6-loader`** — a one-shot app for a factory P4-WIFI6's C6, landed through the OTA
  of ESP-Hosted, the firmware the C6 ships with. It writes what a wired flash of p4-radio writes,
  in an order a power cut survives, and plans every write from the table it boots under
  (`wartui_proto::first_flash`). Built with `rehearse`, it writes only into flash no table uses.
- **`firmware/p4-c6-loader`** — the P4 half of that first flash: an ESP-IDF C app, built with
  `build.sh` and ESP-IDF v5.5.4, that pushes the C6 loader over SDIO and relays its lines to
  `wartui update-device`'s setup of a new board (`crates/wartui/src/flash/setup.rs`).
- **`firmware/radio-image`** — the host-side crate both the P4 bridge's and the C6 loader's build
  scripts build p4-radio through, so both embed the same app.
- **`firmware/common`** (`wartui-firmware`) — chip-level code the firmwares need and that needs
  `esp-hal`, so it cannot live in `wartui-proto`: the reset funnel `reboot()` and `reset_cause()`,
  the bridge's reset-surviving phase marker (`phase`), every firmware's last panic kept across the
  reset (`last_panic`), the P4's u-blox I2C GPS reader behind the `gps` feature (`gps`), the
  supply and die readings a node's heartbeat and the C6's health report carry, the die less the
  chip's eFuse calibration (`health`), and
  updates on flash, the slot, the switch and the trial, and the P4's settings sector (`ota`).
  Each firmware depends on it by path and selects its chip feature in that dependency. It is its
  own workspace so its own clippy lints it; a firmware's clippy compiles it without linting it.

### The engine/runtime split is load-bearing

`wartui_core::engine::FleetEngine::handle` is a **pure synchronous state machine**: `Event` in,
`ActionBatch` out. It reads no clock (time arrives as `Now`, carrying both a monotonic `Instant`
and unix millis), touches no socket, opens no file. `wartui_core::runtime::drive` is the only
place that reads a clock and performs actions. This is what makes liveness aging, reboot
detection, adoption against the P4's reported plan and the run's scan start and restart rules
testable in microseconds against a clock the test invents
(`crates/wartui-core/tests/integration/engine.rs`). Do not reach for `Instant::now()`, I/O or
`async` inside `engine`. An over-the-air update is split the same way: `ota::OtaSession` is the
pure state machine and `runtime::drive_fleet` its driver, running every node's session at once
(`crates/wartui-core/tests/integration/ota.rs`). So is the P4's planner:
`wartui_proto::fleet::Fleet` is pure, `firmware/p4-bridge/src/fleet.rs` drives it, and
`crates/wartui-proto/tests/integration/fleet.rs` tests it.

Operator keypresses are `Event::Command`, not methods — a keypress and a heartbeat have to be
ordered against each other. Only `c`, `p` and the waiting-for-GPS pop-up's `Enter` get that
far, beside the `StopScan` a quit sends and the `SetGpsSky` the session sends as the GPS modal
opens or closes (`wartui_app::session::Controls`); channels are the P4's.

### Store is the system of record

`store` is SQLite behind one owner thread with batched transactions and a bounded queue that
**drops rather than blocks** (a stalled engine misses everything, the bridge's reports and every
node's heartbeats included). A capture file holds one run: `Store::create` refuses a path that
exists. `export` (WiGLE CSV) is a view over the store, re-runnable against a finished or
still-running capture. Each bridge status is a `bridge_status` row, with a `bridge_queue` row per
queue and a `bridge_bluetooth` row for its Bluetooth host link: owner, bonds, pairing window,
central and the C6's counters, kept over either link. The `bridge_status` row also keeps the
bridge's own health, the P4's die temperature and the C6's die temperature, rail and heap, and the
carrier's node supply as the P4 takes it to be.
`capture.link` is the link the host used,
written once at creation (`store.rs` `//!`). `SCHEMA` changes shape as freely as the work needs.
Each change bumps `store::SCHEMA_VERSION`, and a capture stamped anything else is refused rather
than migrated.

Positions resolve fresh per record through `PositionChain`, trying its tiers in the order the
caller builds them, which `wartui_app::position::Sources` decides for every front end: a host GPS
pinned with `--gps` → the bridge's GPS (its bytes fed in by `runtime::drive`; only the receiver's
aiding replies reach the engine) →
a phone's location services (standing down while a tier above holds a fix run) → a host GPS found
by `discover` (NMEA on its own thread, standing down while the bridge's receiver is sending
sentences, or on the Pager only while it holds a fix run) → static `--lat`/`--lon` (test only: it
marks the capture as test data, which is never uploaded) → nothing. `wartui run` has no phone tier.
A `FixFeed` tier takes typed fixes from a phone's location services and stores `platform`,
and refuses a fix whose reported accuracy is missing or worse than 100 m: that keeps cell-tower
fixes out and takes Wi-Fi-assisted ones, since a sighting left unplaced is lost to the game.
`runtime::drive` calls `PositionChain::stand_down`, which applies each tier's stand-down rule.
Which tier answered is stored per row.

## Invariants that are easy to break

These bite from a distance — from a file other than the one that owns them — so the reasoning
is here rather than only in a `//!`.

- **One wire is not ours: the WardriveESP service.** The C6 offers it to a phone while
  `wardrive esp` is on. It carries text lines in the vendored protocol's frames, written from
  `docs/vendor/wardrive-esp/PROTOCOL.md`, and shares no path with host frames or the node bus: a
  phone's command arrives as its own radio-link record and never reaches the host frame decoder.
  → `crates/wartui-proto/src/wardrive_esp/mod.rs` `//!`, `docs/wardrive-esp.md`
- **The wire is ours, in both directions, and shares nothing with the vendor's.** Every node-bus
  transfer is a fixed 1,044 bytes with a magic, `bus::BUS_VERSION` and a CRC, carrying records of
  a type byte, a length and a body. The type byte is the message, numbered per direction: up,
  `Heartbeat` (63 bytes, its prefix and the node's MAC first), `Sightings` (3 plus records of 12
  plus the SSID and the trailer, up to 1024), `UpdateStatus` (6), `Panic` (the MAC and up to
  240 bytes of the last boot's panic text, 6 to 246) and `Listen` (7 plus 12 per channel dwelt on
  since the last, 19 to 499); down, `Assign` (8), `Stop`
  (empty), and `UpdateBegin` (41), `UpdateChunk` (6 to 1029), `UpdateCommit` (1), `UpdateAbort` (1)
  and `UpdateConfirm` (empty). The P4 checks the framing and passes every node record to the host
  as `FromNode`, heartbeats included, and every host `ToNode` to its node. It reads heartbeats for
  its planner, authors every `Assign` and `Stop`, and builds the `UpdateChunk`s from its node image
  cache; the host sends a node only an update's other records. Encode/decode is written out by
  hand, never by
  transmuting a packed struct, and pinned byte-for-byte in
  `crates/wartui-proto/tests/integration/bus.rs` and `tests/integration/wire.rs`. Link frames are
  up to 1152 bytes each way. `docs/node-bus.md` has the table.
- **A wire change means updating every node at once.** `wartui-proto` is a path dependency of every
  firmware. A record whose body is not its type's length is counted as `incompatible` and named in
  the footer (`N frames from an older firmware — update`), never admitted to the node table and
  never half-decoded. A heartbeat whose prefix names another major or minor is the exception: its
  node is shown as `needs update` (older) or `newer firmware` (newer), and the P4 leaves it out of
  its plan and sends it nothing. Once its heartbeat has named that version, its sighting batches
  are counted `incompatible` and not recorded. The P4 decodes heartbeats and sighting batches and encodes `Assign` and
  `Stop`, so a change to those four layouts costs a P4 reflash too (`wartui update-device`, from
  the same tree); any other node message passes through it unread and does not.
  `wartui update-nodes` updates the nodes over the bus.
- **The sighting trailer means what the kind says it means, and the wire layer never interprets
  it.** For Wi-Fi it is the roaming consortium element's body verbatim; for BLE it is a flags
  byte (random address, connectable), then two bytes of company identifier when the advertiser
  sent one. The split is made once, in the engine's
  sightings path, per record; keeping `bus` byte-transparent over the trailer is what lets a change
  to how an identifier is *read* cost a re-export rather than a reflash.
  → `crates/wartui-proto/src/bus/sighting.rs`, `SightingMsg::ext`;
  `crates/wartui-proto/src/beacon.rs`, `rcoi_text`; `crates/wartui-proto/src/hci.rs`,
  `BleTrailer`; `crates/wartui-core/src/engine/rx.rs`
- **Nothing here is compatible with an earlier wartui, and that is the policy until 1.0.** No
  migration path is built for a fleet mid-upgrade and no code reads an older wire format to be
  helpful about it. Nothing decodes or drives a node on another major or minor: the P4 never
  assigns it and the host never records its sightings. Both identify it by the frozen heartbeat
  identity, and `wartui update-nodes` updates it, so update the fleet together. The node
  firmware's `version` in `firmware/node/Cargo.toml` is bumped on every change to what its image
  builds from, Markdown aside: before 1.0 a minor bump may break the wire and a patch bump may not.
  `bus::NODE_VERSION` mirrors it, and `crates/wartui-proto/tests/integration/version.rs` fails
  when they differ. `firmware/p4-bridge`'s version follows semantic versioning instead, for the
  host link's unfrozen messages: a changed message's bytes is a major, a new message a minor, and
  a patch changes none. `link::BRIDGE_VERSION` mirrors it, `tests/integration/version.rs` fails
  when they differ, and `crates/wartui-proto/tests/link_messages.txt` holds every message's bytes,
  so a change without its bump fails a test.
  The node's `trial` sector layout, which one image writes and the next reads, is frozen with the
  bus's core (`crates/wartui-proto/src/ota/trial.rs`). **No version marker but
  `store::SCHEMA_VERSION` moves until 1.0**, whatever a layout does. The workspace version in the
  root `Cargo.toml` names a release and moves with each tag; it is not a compatibility marker.
  `bus::BUS_VERSION` names the node bus's frozen core and never moves: the host can update any
  node in the field over that core, so a fleet survives every other change.
  `store::SCHEMA_VERSION` moves with any change to a table, column or index, or to what a stored
  value wartui reads back means. A scan-table change does not move it: `assignment.channels` holds
  the indices the bridge reported, read against the scan table of the build that wrote the row, and
  no wartui code decodes the column against the scan table.
  `.claude/skills/capture-review/scripts/survey.py` decodes it with its own mirror of
  `SCAN_CHANNELS`, so it reads a capture written under another scan table in the mirror's terms.
  `store_keeps_schema_shape_when_schema_version_unchanged` compares the SQL of every table, index,
  trigger and view, comments and whitespace aside, and fails on a difference without a bump. It
  cannot see a change in meaning or a pragma, so the written rule alone enforces a bump for a
  change in meaning. **The store has no migrations before 1.0 either.** `check_version` refuses
  any marker but its own — a lower one
  as firmly as a higher one. A capture with another marker is somebody else's file, and the fix is
  a new `--db` path rather than a `migrate` arm. Bringing one forward would mean deciding what an
  older build meant, which is the compatibility this policy declines to claim: a stored
  `ChannelSet` is the indices the bridge reported, read against the scan table of the build that
  wrote them.
- **The P4's planner is the only author of an assignment.** There is no operator override, no
  per-node mode and no flag: `wartui_proto::fleet::Fleet` decides what every node scans and sends
  every `Assign` and `Stop`, and the host authors no node record but an update's. That is what
  lets the fleet table and the store read a node's share as the plan's without asking who put it
  there. It has four inputs, all the bridge's: the pool, kept in NVS and set by `SetPool`; the
  planner and its sparse node count, kept in NVS and set by `SetPlanner`; the scan mode, set by
  `StartScan { bluetooth }` and `StopScan`, or by a linked phone's session, in Wi-Fi or Bluetooth
  mode, stopped too by a `Begin` the P4 takes for its own image, and kept nowhere; and a linked
  phone's channel list, which outranks the pool while the phone holds it and is kept nowhere.
  Which node scans Bluetooth is its pick, not an input. The host's `Command::SetPool`,
  `SetPlanner`, `SetBluetooth` and `StopScan` only ask, and the engine believes what the next
  `Status` or `Fleet` report says.
  → `crates/wartui-proto/src/fleet.rs` `//!`; `crates/wartui-core/src/engine/scan.rs` `//!`
- **Only heartbeating nodes are assignable or in the plan.** The P4 plans by slot: a member is a
  present slot that has heartbeated within `fleet::HEARTBEAT_TIMEOUT_MS` (20 s), and its
  assignment goes to that slot. A slot the P4 counts absent leaves the members at once, until its
  next heartbeat, and its share goes at the cut that follows (`fleet::REGROUP_MS`). The timeout is the backstop for a node that answers the bus but has stopped
  heartbeating. The host mirrors the rule for the view with the same 20 s, dropping a node on the
  first `Status` that shows its slot absent (`crates/wartui-core/src/engine/mod.rs`, `on_bus`,
  `is_assignable`). `stale`, `not found`, `no heartbeat` and
  silence are deliberately distinct states, and `SCAN_CHANNELS` order is load-bearing: never sort
  or deduplicate it, because those indices *are* the wire format.
- **A node is only in the plan once it has said what it is.** The P4 makes a slot a member only
  on a heartbeat that decodes and speaks `bus::NODE_VERSION` (its major and minor). A body that
  does not decode is read for its MAC alone and leaves the slot out at once, and a heartbeat from
  another MAC than the slot's last starts the slot afresh. `FleetEngine::is_assignable` mirrors
  this for the view, and also refuses a node whose heartbeats carry no `bus::Capabilities` yet:
  `None` means only that nothing but a sighting has been heard from that slot — an ordinary
  few seconds in the life of a node about to be perfectly drivable. A share cut for a node that
  has not said what it is is a share that may be nobody's.
- **Fourteen nodes maximum** (`plan::MAX_NODES`), the node bus's slots (`bus::MAX_SLOTS`): seven
  per bus on the 14-node carrier, and none without a carrier (`bus::NodeBoard`). The P4 plans by
  slot (`bus::Slot`, `A1` to `B7`). The host keys a node's run state by its slot, which every frame
  carries, and learns the slot's MAC from its heartbeat; a heartbeat naming another MAC starts the
  slot afresh. The operator reads a slot through its board's label, `N1` up on a carrier, and the
  store keeps the bus name.
- **Delivery is the P4's, and delivery is not adoption.** The planner takes a send as reaching
  its node only on the bus ack of the transfer that carried it, never on a successful enqueue.
  Every heartbeat carries the epoch the node holds, or 0 for none. A node adopts an assignment
  only when its epoch differs from the one it holds, so re-sending an identical one is
  acknowledged and silently discarded. If a node's heartbeat reports an epoch other than its want
  while nothing is in flight, the record did not land after all, and the planner re-sends it
  under the same epoch on that heartbeat rather than waiting. The planner never deals a node the
  epoch its heartbeat says it already holds (`fleet::next_epoch`), because a P4 that reboots under
  running nodes restarts its counter while they keep theirs. The host sees no delivery of the P4's
  sends: it reads a node as holding its share when its latest live heartbeat carries the epoch
  the last `Fleet` report gives that slot.
  → `crates/wartui-proto/src/fleet.rs` `//!`, `next_epoch`;
  `crates/wartui-core/src/engine/snapshot.rs`, `NodeView::adopted`
- **`IndexRun` describes a *pool*, never the shape of an assignment.** An assignment is a
  `ChannelSet` naming any subset of `SCAN_CHANNELS`, so `plan_with` deals a `ChannelSet`, the
  pool's channels or a phone's list, through the fleet's `Dealer` rather than steering around run
  boundaries. The plan has no phases; it changes when membership, the scan mode, the
  Bluetooth pick, the pool, a phone's list or the planner changes, and at no other time
  (`Fleet::settle`). A membership change, and the pick it moves, waits up to `fleet::REGROUP_MS`
  so a group of joins or leaves costs one cut; every other change cuts at once.
- **An updated node image is confirmed only by hearing the bridge.** The first record from the P4 a
  trial image decodes — assign, stop, update confirm or an update record — marks it valid; nothing
  else does, because hearing the bridge is the whole test. A stopped P4 sends an idle node
  nothing, so on a stopped fleet `wartui update-nodes`'s `UpdateConfirm` or the next scan's
  `Assign` is what confirms a trial image. Rollback is the node app's
  job, since the prebuilt espflash bootloader has none and reads no image state: the third
  unconfirmed boot returns `otadata` to the other slot. The `trial` flash sector, not `otadata`,
  records which slot is on trial and how many times it has booted, one cleared bit per boot,
  because power cycles are routine on these nodes and RTC memory does not survive them. With no
  watchdog, those power cycles are also what rolls back a hung image. Every step's flash writes
  are ordered so a power cut cannot leave an image running untrialed. The P4 bridge's C6 shares
  the trial: its image is confirmed once it has heard the P4's hello and its Bluetooth host has
  started advertising, one that has not advertised 30 s after boot restarts itself, and that
  restart and the P4's resets count its boots. So does the P4: the first host frame it decodes confirms its image, which a phone's command is not, and a trial boot arms its RTC watchdog,
  whose resets count its boots, so a hung P4 image or one no host hears rolls back after three.
  → `firmware/common/src/ota.rs` `//!`, `crates/wartui-proto/src/ota/trial.rs` (the sector's fixed
  layout), `firmware/node/README.md` § "Over-the-air updates", `firmware/p4-bridge/src/update.rs`
- **No API key or excluded SSID reaches a log, at any level.** An operator attaches a log to a bug
  report, and an excluded SSID is often their home or office network. Any `?` field on a type
  that holds the keys or the list, or a toml error's own `Display`, which quotes the offending
  line, breaks this from a distance. → `crates/wartui-app/src/settings/mod.rs`, `ApiKeys`'
  `Debug`, `read_key`, `read_api_keys` and `TomlError`; `crates/wartui-mobile/src/settings.rs`,
  `KeysShown`'s `Debug`, since a masked key still shows part of it, and `SettingsIntent`'s, which
  prints neither a key nor an SSID; `crates/wartui-desktop/src/log.rs`, `UREQ_PROTO`
- **No Bluetooth bond's key reaches a log, at any level.** It lets whoever reads the log decrypt
  the link and pass for this host. TrouBLE's `BondInformation`, `LongTermKey`,
  `IdentityResolvingKey` and whatever holds one, an `Identity` or a `ConnectionEvent`, print it in
  `Debug`. So `wartui-central` holds bonds in a type that does not, and enables the `log` feature of
  neither `trouble-host`, which logs identity keys at the pinned rev, nor `bt-hci`, which handles the
  command that carries the long term key. → `crates/wartui-central/src/bonds.rs`, `Bond`;
  `crates/wartui-central/Cargo.toml`
- **`clippy::all` is denied workspace-wide, in every firmware too, and so is `unsafe_code`.** The
  host allows it on four functions, the Raspberry Pi firmware mailbox ioctl
  (`crates/wartui-desktop/src/health.rs`, `mailbox_call`), the kernel clock's synchronization
  state (`crates/wartui-desktop/src/clock.rs`, `kernel_clock`), setting `O_NONBLOCK` again on a
  serial port (`crates/wartui-desktop/src/serial.rs`, `update_status_flags`) and the adoption of a USB
  descriptor by its number (`crates/wartui-usb/src/fd.rs`, `adopt_vetted`, which `adopt` calls). `firmware/common` allows two more for the node's heartbeat and the C6's health, both PHY blob reads:
  the rail voltage (`health::vdd_mv`) and the die temperature (`health::die_temp_c`).
  `firmware/p4-bridge` allows two: the slice over its mapped PSRAM (`cache::map`) and the
  `DmaRxBuffer` impl that hands the host UART's receive ring to UHCI
  (`impl DmaRxBuffer for host_rx::Ring`). Avoid `unsafe` wherever a safe route exists. Any further
  `unsafe` — a new `#[allow(unsafe_code)]`, or a new `unsafe` block inside a function already
  allowed — is the
  user's decision, made in review, never a convenience, and committing it needs their approval
  first. An uncommitted experiment, such as a throwaway build that measures what a raw register
  access would buy, may add it freely, through per-function allows and never by relaxing the
  `unsafe_code` lint in a `Cargo.toml`. Check a diff for `unsafe` before committing it.
  `crates/wartui/tests/integration/unsafe_sites.rs` fails on any site or `unsafe` count not in its
  list, and on an allow without a `reason`, so a new site updates that list and this bullet in the
  same PR.

### Load-bearing, and reasoned where they live

Each of these is enforced in one place and explained there at length. The claim is here so an
edit stops; follow the pointer before changing the rule.

- **A record-carrying transfer is acknowledged, an idle one never**, so an idle transfer cannot
  acknowledge lost data. Toward the P4 each slot is stop-and-wait. Toward a node the P4 keeps two
  numbered flights out and the node takes them strictly in order, dropping any flight past one it
  missed, and any but a `SYNC` flight until it has taken one since boot. So delivery toward a node
  stays in order: the host's update session counts on it. Every message is safe to take twice.
  → `crates/wartui-proto/src/bus/mod.rs` `//!`, `crates/wartui-proto/src/bus/window.rs`
- **Finding the bridge means transmitting into what is opened**, so the sweep opens CH343s and
  nothing else, which means finding a bridge never writes to a node, and `wartui reset` — which
  transmits before anything has identified itself — never sweeps at all. A CH343 reports a serial
  number of its own, so the bridge's address is learned only by asking: any CH343 gets
  `Identify` every 500 ms for up to 3 s (`serial::probe`), for `wartui ports`, `update-device` and
  an address `--device` names, and the CH343's serial number is remembered beside the address so
  a run opens that port first.
  The GPS search is the other side: it opens everything but the fleet's boards (any CH343 and any
  Espressif vendor ID), and writes to none of them. The Pager holds it to its USB-A port by USB
  location (`GpsConfig::behind`), since the serial chip inside the Pager passes for a receiver.
  `discover_ports` lists those boards for `flash-nodes`, `update-device`, boot watching and
  `wartui ports`, and `discover_bridges` is what the sweep, the probe and `reset` read.
  → `crates/wartui-bridge/src/ports.rs` `//!`, `serial::probe` /
  `serial::select` / `serial::unambiguous_bridge`, `crates/wartui-desktop/src/discover.rs` `//!`
- **A connection starts at its first `Ready`, on both links, and asks with `Identify` until one
  answers.** What decodes ahead of it was written before the connection and is dropped
  (`gate`), and until a `Ready` whose rest the host reads, it decodes only the frozen messages. Over USB a connection asks a CH343 every 500 ms, and any other port once. A CH343
  drains its UART, and a P4 booting behind it loses the first `Identify`. A path named with
  `--device` that is not a listed CH343 may be a node, and a node that is not reading its USB
  endpoint absorbs exactly one packet and NACKs the rest, which sit in the tty's output queue
  through a `close` that no signal can interrupt — 30 s measured against a node, during which the
  process cannot exit. The transport leaves a thread held in `write` or `close` behind after 2 s,
  and `main` names the port it holds. Once proven, a USB connection that has written nothing for
  10 s sends a `GetStatus`, or an `Identify` toward an incompatible bridge, which decodes no other
  host frame, since the P4 stops writing to a host it has not heard from in 15 s.
  Over Bluetooth
  a connection asks every second once its notifications are open, because a bonded central's
  subscription outlives its connection and the bridge's `Ready` can go by before the transport
  listens, and it sends no keepalive, since that gate never closes on silence.
  → `crates/wartui-bridge/src/lib.rs` `//!`, `src/gate.rs` `//!`; `src/serial.rs`, `connect`'s
  `identify` arm, `KEEPALIVE` and `PORT_CLOSE_WITHIN`; `src/ble.rs` `//!`, `IDENTIFY_EVERY`
- **Never set DTR or RTS on a serial port, or ask `serialport` to.** The kernel raises both
  together on open, which a node's USB Serial/JTAG ignores and the P4 board's CH343 carries to a
  real auto-reset circuit on the P4's EN and GPIO35, where both together are inert too. Moving one
  without the other is the reset sequence, so `.dtr_on_open(false)` reboots the board it was being
  polite to. → `crates/wartui-bridge/src/ports.rs` `//!`; `crates/wartui-desktop/src/serial.rs`,
  `open_port`; `crates/wartui-usb/src/fd.rs`, `FdPorts::open`, which sends no
  `SET_CONTROL_LINE_STATE`; `crates/wartui-bridge/src/pipe.rs`, `Ports::open`
- **The Pager's Bluetooth adapter is given back on every exit, by a process of its own.** The MIPS
  build aborts on a panic and the firmware ends a payload with `SIGKILL`, so no `Drop` or handler in
  the app can promise it. `wartui-pager --hold-adapter` makes every change and undoes it when its
  standard input ends, which the kernel sees to however the app ends. So nothing else changes
  `blue5` or btusb, nothing but `Held` keeps the pipe's write end, and the helper stays in a process
  group the firmware's signals do not reach. For a Bluetooth capture the helper holds `pineapd`'s
  GPS too, off last and back last, so the app never calls `pineapd::take` for one. A journal it
  locks covers its own death. The change to `blue5` is left uncommitted, but someone else's
  `uci commit` can save it, and a reboot then keeps it. So the give-back reads the setting
  afterward, and corrects a saved one with the only `uci commit` wartui runs: for `blue5` alone, and
  never with anyone else's change pending. Each wait for the helper is the sum of its steps' limits,
  never a number beside them. Only interface `:1.0` is ever written to btusb: unbinding `:1.1` alone
  hangs the Pager's kernel until it reboots.
  → `crates/wartui-pager/src/adapter/mod.rs` `//!`, `Interface`, `restore` and `give_back`;
  `src/adapter/keeper.rs`, `Held`
- **The planner deals only to a slot that is sniffing**, and what no slot can take comes back in
  `Plan::unreachable` rather than being dealt anyway. A `Job::Bluetooth` slot takes nothing, so a
  fleet whose one member held the scan would report the whole pool, and the P4 gives Bluetooth to
  no member below two.
  → `crates/wartui-proto/src/plan/mod.rs`, `plan_with`; `crates/wartui/README.md` § "Choosing channels"
- **Channel 14 is in no pool and is never dealt**, and stays in the scan table because that table's
  indices are the wire format. → `crates/wartui-proto/src/plan/channels.rs`, `UNSUPPORTED_INDEX`
- **At most one node scans Bluetooth, by default none does, and it is that node's whole job.**
  `ASSIGN_FLAG_BLE` is never a property of the flashed firmware. Whether a node scans Bluetooth is
  the operator's choice of scan mode (the settings' `scan bt` row, `wartui scan start --bluetooth`,
  or the mode a front end starts a capture in, `SessionConfig::bluetooth`, such as the Pager's two
  Start items); which node is the P4's pick: none below two members, so a lone node keeps Wi-Fi,
  the current pick while it stays a member, and else the highest member slot.
  The node holding it is dealt no channels and is counted in `Plan::node_count` anyway, because
  that reports the fleet size the plan was cut for rather than a census of who is sniffing. An
  empty `ChannelSet` is sent only with the flag beside it; without it, a node told to scan nothing
  parks while the fleet believes it is sweeping, and `Plan::assign_for` refuses to build that
  frame.
  → `crates/wartui-proto/src/plan/mod.rs`, `Job` / `Plan::channels_for` / `assign_for`;
  `crates/wartui-proto/src/fleet.rs`, `pick_bluetooth`; `docs/phase-2-findings.md`
- **A heartbeat read behind the bridge is history.** A host that falls behind a busy fleet drains
  the bridge's queue late; the bridge's clock stamps run ahead of the host's, and the gap is the
  lag. How much lag counts as behind depends on the link: Bluetooth clumps delivery by its
  connection interval, so its line is wider than USB's. Such a heartbeat's epoch is not believed:
  it does not set what the node holds, so the view never shows a node adopting from one, and its
  epoch 0 never reads as a restart. A falling counter in it still does. Delete the check and the
  symptom is a plausible-looking lie rather than an error.
  A connection starts caught up, which is safe only because nothing older than it reaches the
  engine: a bridge clears its queue when a host connects, and the transport drops what decodes
  ahead of a connection's first `Ready`.
  → `crates/wartui-core/src/engine/lag.rs`, `note_arrival` / `reading_live` / `behind_us`;
  `crates/wartui-core/src/engine/rx.rs`, `on_heartbeat`; `crates/wartui-bridge/src/gate.rs`,
  which both transports read through
- **Every reset goes through `reboot()`.** On a C5, a bare `software_reset()` before
  `esp_hal::init` has cleared `reset_event_bypass` does not reboot the board, it stops it.
  `esp-hal`'s C5 `pre_init` clears it; both firmwares share the one funnel so every reset takes
  the benched path. → `firmware/common/src/lib.rs`, `reboot`
- **The radio link's core is frozen around the UART, even before 1.0**, so any P4 build can
  identify and update any C6 build and a link change never costs a wired flash.
  → `crates/wartui-proto/src/radio_link/mod.rs` `//!`
- **The node bus's core is frozen, even before 1.0**, so any host and P4 can identify and update
  any node build, and a node never needs a wired flash.
  → `crates/wartui-proto/src/bus/mod.rs` `//!`
- **The host link's core is frozen, even before 1.0**, so any later host can reach, identify,
  update and restart any bridge that carries it. `link::FRAME_VERSION` is 2 and never moves.
  → `crates/wartui-proto/src/link/mod.rs` `//!`
- **A bridge on another major, or another build of this one, is incompatible: the host shares the
  frozen core with it and nothing else.** Its `Ready`'s rest goes unread, and it is reported as
  `LinkEvent::Incompatible`, never as a connection. Toward it the host reads `Ready` and `Update`,
  sends `Identify`, `Reset` and `Update`, starts no capture and updates it; every other command
  refuses it with one wording, and `update-device` and a phone's `updateBridge` are the fix. A
  bridge a minor apart is compatible and a note. The send rule is enforced once, in `LinkHandle`'s
  sends, from a flag the transport sets from each `Ready`, since over USB a bridge turns
  compatible under a held connection. → `crates/wartui-bridge/src/lib.rs` `//!`, `src/gate.rs`
  `//!`; `crates/wartui-app/src/view/faults.rs` `//!`
- **The P4's core 1 stays off.** Every future, the microSD card's included, is joined on core 0,
  and nothing calls `start_second_core`. esp-hal's flash driver parks the other core for every
  flash operation, wherever it is, whenever that core runs this firmware, so a core 1 parked
  holding a lock leaves core 0 spinning on it: on the bench,
  `update-device` updates restarted or hung the P4. → `firmware/p4-bridge/src/sd.rs` `//!`,
  `docs/p4-sd-findings.md`
- **The SD log is the lowest-priority work on the P4, and never waits on anything or makes anything
  wait.** Producers copy each record into a ring that evicts its oldest, and a snapshot asks the
  C6 for nothing. The writer yields after every card step and every block it stages, and gives way
  to an update of the P4 or a node image upload. A fault in it stops only the writer. Its FAT32
  rules are load-bearing: one cache per kind, FAT and directory; data before the link that points
  at it; FAT1, then FAT2; new clusters marked end-of-chain in both FATs before their data; and a
  delete marks the entry `0xE5` before it frees the chain. A host's file requests are served
  between the writer's tasks: reads go through `sd::read`, which checks the file's entry again
  after its data and writes nothing, and deletes through the appender's own delete. In
  `crates/wartui-proto/tests/integration/sd_append.rs` the flush-step test pins the flush's order,
  the deleted-entry test the one cache, and the power-cut replay, which cuts after every write, an
  oldest-file or a named delete's included, the rest. Changing one needs that replay to pass.
  → `crates/wartui-proto/src/sd/append.rs` `//!`, `firmware/p4-bridge/src/sd_log.rs` `//!`,
  `firmware/p4-bridge/src/sd.rs` `//!`
- **The P4's I2C0 is shared** by the GPS reader and the carrier's I/O expander, behind one mutex.
  Lock it per transaction, never across an await on anything but the bus, or one stalls the
  other. → `firmware/common/src/gps.rs` `//!`, `firmware/p4-bridge/src/carrier.rs` `//!`
- **Over USB, a restart of either chip is invisible unless the host compares uptimes**, because
  the CH343 stays on the bus through it, so the connection holds, and the uptime in `Ready`'s
  frozen core is the C6's, which the P4 resets at its own boot. Both transports read each `Ready` through the same
  gate, so a new life under a held connection is reported on either; over Bluetooth a restart of
  either chip also drops the link. → `crates/wartui-bridge/src/gate.rs` `//!`, `is_a_new_life`
- **The P4 writes nothing to a host until one attaches, and queues nothing until then.** A USB
  host attaches with a decoded frame, since the P4 cannot see the CH343's DTR, and its gate closes
  15 s after the last one: three of the engine's 5 s status polls. A Bluetooth central attaches by
  subscribing on an encrypted, bonded link, and lets go when it unsubscribes, disconnects or the C6
  restarts, never on silence. A phone attaches by subscribing to the WardriveESP stream while
  `wardrive esp` is on and USB does not hold the queue. It needs no bond, is sent lines and never
  frames, and its release stops the scan. Frames produced while no host is attached are dropped, and attaching
  clears whatever is queued before it is served, so a host never reads a backlog from before it
  attached. Bytes already past the queue still reach the port, and the host drops every frame that
  decodes ahead of the connection's first `Ready`. The fleet planner runs regardless: a P4 with no
  host keeps scanning, its reports are dropped, and the announcement that attaches a host carries
  the current plan.
  → `firmware/p4-bridge/src/host.rs` `//!`, `src/ble.rs` `//!`, and `src/main.rs`,
  `Shared::push_host`
- **One host owns the P4's host queue, and an `Identify` never takes it from a Bluetooth host or a
  phone.** There is one stream and one credit window, so the queue goes to USB, to a central or to
  a phone, never two. A UART0 frame takes it from a phone with no notice, and the C6 admits no
  phone until UART0 has been silent 15 s.
  Any other UART0 frame takes it, so `update-device` over USB always gets in, and the central is
  told why. An `Identify` while a central owns it gets a `Ready` written straight to UART0: `wartui
  ports`, `--device` lookups and a probe from another PC all send one, and taking the queue for
  each dropped what was queued for the central. Once UART0 falls silent for 15 s, a central still
  subscribed takes the queue back.
  → `crates/wartui-proto/src/host_owner.rs` `//!`, `firmware/p4-bridge/src/ble.rs`
- **Only an encrypted central holding a stored bond subscribes to or writes the wartui link.** The
  attribute table requires encryption, but Just Works gives an unbonded link the same level, so
  the C6 checks the bond itself before a write is forwarded or a subscription counts, and drops a
  central that cannot bond, whose bond the P4 dropped while it was connected, or that reads no
  stream for 30 s. With `wardrive esp` on, any central subscribes to the WardriveESP stream and
  writes its commands, which reach only the phone's session. A central reads one stream, the
  first it subscribes to, and one central connects at a time, so a linked phone keeps a Bluetooth
  host out and USB always gets in. The C6 sends no Security Request, which a phone would answer
  with a pairing prompt: a host starts its own pairing. A central that, 3 s after connecting, has
  asked nothing of either service, has neither paired nor encrypted, and inside the pairing window
  has exchanged no MTU is silent and dropped, and while phones are admitted the phones' set rests
  after it, up to `ble::REST_MAX_MS`.
  → `firmware/p4-radio/src/ble.rs` `//!`, `authorized`, `revoke`; `crates/wartui-proto/src/ble.rs`,
  `Rest`
- **The C6's host stream credit is an absolute stream position, not a sum.** It is the offset, in
  the P4's own offsets, up to which the C6 is done, so every `HostStart` and `HostBytes`
  resynchronizes it and a restart of either chip cannot skew it. A sum kept from the C6's boot
  would leave the P4 holding more credit than it sent after a restart, and it would never send
  again. A lost packet is credited as though sent, and costs the central its frame, or a phone
  its line (`resynced_bytes`).
  → `crates/wartui-proto/src/radio_link/inflow.rs` `//!`
- **A central's write group ends with a write request**, and its earlier pieces are writes without
  response. TrouBLE queues 8 writes per connection and drops the rest, and the C6 answers the
  request only once it has forwarded that piece, so a central has one group outstanding at most,
  a write short of that queue. A group carries the frames queued together, since Down is a byte
  stream. A request whose write the C6 dropped is refused, and the transport ends the connection.
  → `crates/wartui-bridge/src/ble.rs` `//!` § "Writes", `firmware/p4-radio/src/ble.rs` `//!`
- **The C6 serves an ATT MTU of `ble::ATT_MTU` (247)**, so a write toward the bridge carries at
  most `ble::DOWN_VALUE_MAX` (244) value bytes, and wartui's transport caps its writes there
  whatever the MTU. The size is TrouBLE's packet pool, 251 bytes, set in
  `firmware/p4-radio/.cargo/config.toml`, so the C6 builds from that directory, and `src/ble.rs`
  fails a build whose pool disagrees. One notification then fills one link-layer packet and fits
  one ACL packet, which esp-radio 1.0.0-rc.0's `send_packet` still requires, so the pool goes no
  higher. A received packet may arrive as a chain of buffers, which rc.0 copies whole
  (esp-rs/esp-hal#6799): never use an esp-radio older than rc.0 with this pool.
  → `crates/wartui-proto/src/ble.rs`, `ATT_MTU`; `firmware/p4-radio/README.md`;
  `docs/ble-host-link-findings.md#the-packet-pool-at-251`
- **A host matches the bridge's advertised id, never its name or address, and the wartui set
  advertises from its own static random address.** A phone that has linked reconnects by address,
  so on a shared address it lands on the wartui set and holds the C6's one connection. The set
  that pairs is the one on TrouBLE's stack address, so the phones' set and the status beacon name
  the public address in their parameters. → `crates/wartui-proto/src/ble.rs` `//!`,
  `link_address`; `firmware/p4-radio/src/ble.rs` `//!`
- **Every C6 advertisement goes through the extended advertising commands, and the C6 stops every
  set itself when a central connects.** A controller that has taken an extended command refuses
  the legacy ones. TrouBLE stops no set on a connection, and a set left enabled ends its runner at
  the next resolving-list load, which restarts the C6. → `firmware/p4-radio/src/ble.rs` `//!`,
  `stop_sets`
- **The C6's `trouble-host`, and the host's in `wartui-central`, is 0.8.0 from the `wowy/trouble`
  fork, pinned by one rev, with one upstream commit, the move to bt-hci 0.11, and takes no other
  change.** The release builds on
  bt-hci 0.10, whose encoder and parameter-request replies are wrong. The C6 names `bt-hci`
  itself, held at the version `trouble-host` resolves, and the fork goes when a release builds on
  0.11. Move both revs together, and read `wartui-central` against the new one: it relies on what
  this rev does with a lost bond, a full queue and its logs. → `firmware/p4-radio/Cargo.toml` and the
  root `Cargo.toml`, `[patch.crates-io]`; `firmware/p4-radio/README.md` § "Dependency versions";
  `crates/wartui-central/src/lib.rs` `//!`
- **Where the Bluetooth code picks a protocol, it matches every `Stream`, `Holder` or
  `HostOwner`.** An `if phone … else host` gives a third stream the host's arm with no compile
  error. → `crates/wartui-proto/src/radio_link/message.rs`, `Stream::terminator`;
  `crates/wartui-proto/src/host_owner.rs`, `Holder::through_c6`
- **A Bluetooth link is closed before the process exits.** The bridge serves a central for as
  long as it stays subscribed, and a process that exits with the link up leaves BlueZ connected
  to it. `close_all` waits for every Bluetooth transport before `main` returns, so no command path
  has to remember to. → `crates/wartui-bridge/src/lib.rs` `//!`, `close_all`
- **The C6 restarts itself when its Bluetooth host stops, and the P4 keeps its last panic line.**
  A stopped TrouBLE host cannot be started again in place: that resets the controller with no
  disconnection event, and the C6 never advertises again. The C6 panics, and its panic handler
  keeps the reason for the next boot to report. That report reaches a host that has usually gone,
  so the P4 keeps the line and repeats it to every host that attaches.
  → `firmware/p4-radio/src/ble.rs`, `run_host`; `firmware/common/src/last_panic.rs`,
  `firmware/p4-radio/src/last_panic.rs`;
  `firmware/p4-bridge/src/link.rs`, `relay`, and `src/main.rs`, `Shared::announce`
- **Updates follow the link, and a failed one over Bluetooth is recovered over USB.**
  `update-device` and `update-nodes` pick theirs as every command does (`link_for`).
  `update-device` reads its outcome from the frozen `image` and `trial` of each `Ready` that
  answers its `Identify` polls, never from a log line. Over Bluetooth the P4's reboot and its
  C6's update each drop the link, so it reads them across the reconnects, and nothing resumes a
  partly sent image. An upload the host gives up on before it is verified, the bridge's own image
  or the node image cache's, is ended with `Abort` (`wartui_bridge::pace::abort`).
  → `crates/wartui-app/src/update/bridge.rs` `//!`
- **One receiver write in flight: none within 50 ms of the last.** The bridge holds one host write
  for its GPS receiver and drops a write that finds it full, so the engine sends no `GpsWrite`
  within `aid::WRITE_GAP` of the last, across batches. A replayed database or a dump's poll waits
  for a later tick or answer; a rate that would break the gap goes at the first tick it clears.
  → `crates/wartui-core/src/engine/aid.rs` `//!`, `firmware/common/src/gps.rs`, `write`
- **The P4 pumps its planner after every input.** Each heartbeat, presence change, host command
  and tick is followed at once by pulling every record the core owes into its downlink. A
  `StopScan` pumped only after the `StartScan` behind it loses its `Stop` to the new `Assign`, and
  the nodes keep their dedup rings across the restart. A delivery outcome, answered inside a
  borrow of the downlinks, only wakes the driver to pump once the borrow is released.
  → `firmware/p4-bridge/src/fleet.rs` `//!`
- **Send ids split at `fleet::BRIDGE_ID` (`0x8000`).** The P4's own sends carry that bit and their
  outcomes go to its planner; the host's stay below it and their outcomes go to the host. A host
  id with the bit set would be answered to the planner, and the host's update would never hear.
  → `firmware/p4-bridge/src/fleet.rs`, `answer`; `crates/wartui-core/src/ota.rs`, `Ids::take`
- **A stop drains no downlink.** Draining would discard an update's queued records with the
  planner's, and delivery toward a node is strictly in order, so a `Stop` lands after any `Assign`
  queued ahead of it. → `firmware/p4-bridge/src/fleet.rs` `//!`
- **A run stops a P4 found scanning before it starts the scan**, and starts only once the P4
  reports stopped, so each capture begins with every node's dedup ring empty: a start that reached
  the P4 first would replace the `Stop`. A run that waits for a GPS fix still stops at once, and
  holds only the start, until a receiver has held a fix for `FIX_WAIT` or the operator presses
  `Enter`. After that the run restarts a P4 found stopped at once, which is how a P4 that resets
  mid-run comes back. → `crates/wartui-core/src/engine/scan.rs` `//!`, `Startup`
- **The node passes `CA` with 802.11d off for the regulatory domain, and that is not a
  preference**: `esp-radio` defaults to world safe mode with 802.11d on, and the driver refuses
  every channel outside the country's entry in ESP-IDF's table. `CA` lists 2.4 GHz 1–13, where
  `US` stops at 11, and 802.11d off keeps a beacon's country from replacing it.
  → `firmware/node/src/main.rs`, `firmware/node/README.md`
- **Every crate `esp-radio` also depends on is held at the version `esp-radio` resolves.**
  `esp-radio 1.0.0-rc.0` requires `esp-hal ~1.3.0`, which walls off `esp-hal` and `esp-rtos`
  outright. The others — `esp-alloc`, `esp-sync`, `esp-metadata-generated`, `esp-wifi-sys-*` — go
  higher perfectly happily, and a higher one is a *second copy* rather than an upgrade: a duplicate
  `__esp_radio_printf` that fat LTO refuses, or a second `esp-alloc` whose `HEAP` nothing fills,
  which builds and then panics on the first task the radio spawns. The node and the C6 are the firmwares
  that link `esp-radio`; Dependabot ignores them and each firmware's CI job counts the versions; a new `esp-radio` moves all of them at once, by hand.
  → `firmware/p4-radio/README.md` § "Dependency versions"
- **`colorgrad` is held at the version `tui-bar-graph` resolves.** `BarGraph::with_gradient` takes
  that copy's `Gradient` trait, so a higher `colorgrad` is a second copy whose gradients do not
  satisfy it, and `chart.rs` stops compiling (E0277). Dependabot ignores its minor and major
  releases; a new `tui-bar-graph` moves both at once, by hand. → `.github/dependabot.yml`
- **Setting a node's channel is not `set_channel` alone** — without promiscuous mode on across the
  change it does not stick, and a node whose channel silently did not change reads as a dead node
  rather than a bug. → `firmware/node/src/radio.rs`, `park`
- **A node turns off Wi-Fi's disconnected-station power management**, because the radio Bluetooth
  shares sleeps without it, and a Bluetooth scan succeeds at every command and hears nothing.
  → `firmware/node/src/main.rs`, `firmware/node/src/ble.rs` `//!`, `docs/bluetooth-scan-findings.md`
- **A node's promiscuous callback runs in the Wi-Fi task, on a buffer that dies when it returns.**
  It cannot capture state and must not block. → `firmware/node/src/sniff.rs` `//!`

## Conventions

- Module-level `//!` docs explain *why* the design is the way it is, not what the code does; the
  reasoning in them is often the only record of a hardware constraint. Match that register, and
  update the reasoning when the decision changes.
- Documentation should be clear and concise. Link documents when necessary, do not repeat.
  Exception: `README.md` carries the full keyboard list, settings modal included, and surfaces
  any other key usage an operator needs at a glance. Keep its tables identical to
  `crates/wartui/README.md` § "Keyboard commands", and change both together;
  `crates/wartui/tests/integration/readme.rs` fails when they differ.
- **The wartui-carrier's design stays private.** Its PCB designs and layouts are proprietary.
  The P4's and the C5s' pinouts are public, so others can write code for the boards with this
  repo as the example. Docs, comments, commit messages and PRs may give:
  - pins and pin behavior: polarity, pulls, which lines are shared;
  - bus speeds;
  - the I/O expander's I2C address and its port→node map.

  They never give part numbers, component values, the power circuit, the layout or dimensions.
  The lid fan's model, a Noctua NF-A6x15 5V PWM, may be named: it is the operator's fan, plugged
  into the header, not a part of the board.
- **No full real MAC address** in docs, comments, tests, commit messages or PRs, quoted output
  included. Name a board by its last two octets (`96:C4`), the form `--device` takes, and shorten
  a quoted line to them (`…:6A:4C on Esp32S3`). Where a whole address is needed, as in a test, use
  a locally administered one (`02:00:5E:10:44:C0`). Broadcast is fine.
- **Never commit a capture**: no export (`.csv`, `.csv.gz`) and no database (`.db`, or its
  `-wal`, `-shm` or `-journal` file). A capture lists the access points around whoever ran it.
  The `.gitignore` rules are a backstop, not the rule. The `partitions.csv` files are partition
  tables, not captures.
- **The phone app is Wartui, capitalized**: its launcher label and its wordmark. The command,
  the crates, the package names and the binary stay `wartui`.
- **Words and names an operator meets call the board a device**: "the device", "a wartui
  device" ("no wartui device is advertising"), never "bridge". That covers commands
  (`update-device`), flags (`--device`), `wartui.toml` (`[device]`) and release assets. The board
  is one wardriving device, not a bridge to another. Rust identifiers and crate names
  (`wartui-bridge`, `BridgeInfo`) keep the word. Text that names one chip keeps the chip: "the
  device's C6".
- **Name a port by its label on the case**: DATA (the P4's USB-C), POWER (the USB-PD input),
  QWIIC (the Qwiic I2C port, which takes the optional GPS), and each node's USB-C, labeled with
  its slot (`N4`). Never "Type-C" or "the CH343 port".
- **An operator's everyday screens say what the operator sees or does, not which chip does it**:
  the TUI, the Pager, the phone, CLI help and errors (`N7`, not `N7 C5`; "the DATA port", not
  "CH343"; `newer firmware`, not "host behind"). Diagnostics keep their terms: `sniff`, `sd-log`,
  `status`'s bus, radio-link and host-link counters, the `sd` bus clock, `--image`'s merged and
  app-only wording, and first-time setup's progress lines. Each front end's wording tests refuse
  the jargon: `crate::text::jargon_in` in wartui, and the Pager's and mobile's wording tests.
- Use American spellings at all times: in prose, doc comments, identifiers, test names and
  commit messages (`meters`, `behavior`, `color`, `recognize`).
- Write short sentences with one idea each. Lead with what the reader does or sees, then the
  reason. Use a table or list when prose would enumerate flags, states, or messages.
- **Prose says what the project does, not where it was.** Nothing before 1.0 is compatible with
  an earlier wartui, so no reader has one to reconcile this build against: "used to", "no
  longer", "previously", and notes that a thing was renamed, moved or replaced cost a reader the
  present tense and buy them nothing. The reasoning survives the chronology — state the
  constraint that rules an alternative out, not the order the two were tried in. Git history
  holds the change and the commit message explains it. Two exemptions: `docs/*-findings.md` are
  dated bench records and say what a bench measured; `README.md` § "History" is provenance and
  attribution, not a changelog.
- Rustfmt is configured with `max_width = 100` and `use_small_heuristics = "Max"`.
- ktlint formats the Kotlin on its defaults: `./gradlew ktlintFormat` in `android/`, which also
  reaches the binding's smoke test. Both `.editorconfig` files stop ktlint reading one from
  above the checkout. `crates/wartui-ffi/smoke/.editorconfig` sets no rule;
  `android/.editorconfig` sets one, under a `[*.{kt,kts}]` section: a `@Composable` keeps its
  PascalCase name (`ktlint_function_naming_ignore_when_annotated_with = Composable`).
- Tests follow the Rust convention: unit tests live in a `#[cfg(test)]` module beside the code
  they test, and tests that exercise a crate through its public API live under
  `crates/*/tests/`. Most of the suite is the latter; `nmea`, `position` and `export` carry unit
  tests of their own.
- Test names follow the `component_action_when_condition` pattern
  (`engine_increments_reboot_counter_when_heartbeat_counter_decreases`):
  - `component` is the unit under test, named the same way across a file (`engine`, `store`,
    `planner`, `beacon_parser`, `fault_lines`), so a prefix filters to it.
  - `action` is what it does, in the present tense (`increments_reboot_counter`, `rejects_frame`).
  - `when_condition` is the input or state that triggers it
    (`when_heartbeat_counter_decreases`).

  The name says what failed without opening the body; the *why* belongs in a comment inside
  the test, not in the name.

  A Kotlin test keeps the pattern but writes it as a lowercase sentence in backticks,
  `` fun `engine increments reboot counter when heartbeat counter decreases`() ``, a form
  Kotlin's coding conventions keep to tests. Main code keeps ordinary names.
- All work happens on a branch and lands through a pull request; nothing is committed directly to
  `main`.
- An agent asks the user before merging a pull request, and merges only after a yes to that one. It
  asks once the PR is final: CI green, any bench done, the last commit pushed. It names any commits
  added since the last review. A task or an approved plan that includes the merge is not that yes,
  and neither is silence. A task written for another agent carries the same stop.
- Commit messages are clear and concise: an imperative one-line subject, then a paragraph explaining
  what was wrong and why the fix is shaped as it is.
