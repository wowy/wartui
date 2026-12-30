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
- `ios/README.md` — the iPhone and iPad app's manual: its build, its tabs, the simulated device, the
  launch arguments and where its files live. **Keep it true when the app's behavior changes.**
- `firmware/*/README.md` — each firmware's own constraints, including the `esp-*` dependency
  set (`firmware/p4-radio/README.md`).
- `docs/node-bus.md` — the SPI bus between the P4 bridge and its nodes: pins, pin behavior and the
  messages its records carry.
- `docs/wardrive-esp.md` — the WardriveESP service the bridge offers a phone app: what it
  implements and how the fleet maps onto it. `docs/vendor/wardrive-esp/` holds the protocol
  document it is written from, unmodified, with its license and provenance. Never edit that copy.
- `docs/sources.md` — the receivers a capture takes sightings from beside its nodes, such as a
  phone's or the Pager's radios: the feed, deduplication and what the store keeps per source.
- `docs/*-findings.md` — what each bench actually measured, and why several invariants
  below exist. `phase-N` are the fleet's, and the rest are named for what was measured.
- `docs/architecture.md` — every crate and firmware, module by module. Read a crate's entry
  before planning a change in it.
- `.claude/rules/*.md` — one area's invariants and commands each, and the Rust, Android and Swift
  standards. § "Invariants that are easy to break" lists them. Claude Code loads each when a
  file it covers is opened; any other agent reads the ones its change touches.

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

./clean.sh                                                 # cargo, ESP-IDF, Gradle and SwiftPM clean across the tree, and the sccache cache
```

A bare cargo command covers only `wartui`, the workspace's `default-members`. Pass `--workspace`
or `-p` to reach the other crates.

Run it without hardware — the simulator runs a fake fleet on a fake clock:

```sh
cargo run -- --sim 3 --lat 37.7749 --lon -122.4194
cargo run -- ports | status | sniff        # with a device plugged in
cargo run -- --log-file wartui.log run     # the only way to see transport logs
```

See what the view draws without a terminal: `tools/render.py --cols 120 --rows 30` runs the
binary on a pty and prints the screen as text, `--keys jc` presses keys first, and `--device`
points it at the boards attached rather than the simulator. `README.md` § "Suggested tools" says
when to reach for it over the `TestBackend` tests in `crates/wartui/src/tui/`.

Refer to nodes by their slot label (`N7`), which is printed under each node's USB-C port. Use the last two
octets only for devices and USB-attached boards; `wartui ports` names each attached board by its
address, and `crates/wartui/README.md` § "Telling the boards apart" says why that works.

**Never upload to WDGWars or WiGLE without asking the user directly first, every time.** That
covers `wartui upload`, with or without `--yes` or `--to`, the app core's
`CapturesIntent::ConfirmUpload` (`WartuiApp`) run against the real sites, and any request to
either site's upload endpoints (`wdgwars.pl`, `api.wigle.net`), such as curl. An upload publishes
to the user's profile and cannot be taken back. Approval for one upload, or for one site, is not
approval for the next. Tests use a local listener, never the real sites.
**Ask the user before any real request to `wdgwars.pl` for territories, every time**: the
`/api/member-territories` fetch, a retry, or a probe without a key. Tests use a local listener and a
synthetic fixture, never the real site.

Each firmware, and `firmware/common` beside them, is a **separate workspace**
(`exclude = ["firmware"]`): different target, own toolchain pin, own lockfile. `cargo test --workspace` never touches them.

A change to the node's radio start-up, `src/calibrate.rs`, `src/ble.rs` or an `esp-*` version also
needs the fleet check in `firmware/node/README.md` § "Bench check", which no CI job can run.

The commands of one area are in its file:

- `.claude/rules/firmware.md` — each firmware's `fmt` and `clippy`, and `firmware/common`'s
  feature sets.
- `.claude/rules/android.md` — the binding's scripts, Gradle, the NDK the Android checks need, and
  the Compose previews.
- `.claude/rules/swift.md` — the Swift package's test, the iOS app's build and tests, the Swift
  smoke program, and the Swift's format.
- `.claude/rules/pager.md` — the Pager's screens as PNGs, and its payload.
- `.claude/rules/ci.md` — what CI runs, and when.

## Releasing

A pushed `v*` tag runs `.github/workflows/release.yml`, which builds the firmware images, the host
binaries, the Pager payload and the Android app's debug APK (`wartui-android-<tag>-debug.apk`),
and creates the release.

The release PR bumps `[workspace.package] version` in the root `Cargo.toml`, which names every
app's release. Before a release PR or a `v*` tag, follow `.claude/skills/release/SKILL.md`: the
steps, the rc's bench check, and how the notes are generated.

## Architecture

Eleven host crates, strictly layered, the binding's generator beside them, and firmware that shares
the bottom one and a crate of its own.

- `crates/wartui-proto` — `no_std` wire formats and their parsing, and the pure logic both ends
  share: the planner, the SD log, updates. Compiled into the host and every firmware by path.
- `crates/wartui-bridge` — the host side of the link: a `LinkHandle` over USB, Bluetooth or the
  simulator.
- `crates/wartui-core` — the headless half: the engine, the runtime, the store, positions and the
  territory cache. Draws nothing and opens no serial port.
- `crates/wartui-app` — the headless app layer every front end shares: settings, session, ops, view,
  export, upload, territory, update, capture.
- `crates/wartui-mobile` — the app core the Android and iOS apps share. Names no UniFFI.
- `crates/wartui-desktop` — what only a desktop does. The only host crate that names `serialport`,
  `btleplug`, `dbus` or `libc`.
- `crates/wartui-usb` — USB devices driven over usbfs: the device for a phone, through
  `wartui-ffi`, and the Pager's Bluetooth adapter. The only host crate that names `nusb`.
- `crates/wartui-central` — a Bluetooth central on TrouBLE, for the Pager. The only host crate that
  names `trouble-host`.
- `crates/wartui-ffi` — the library a phone app loads, through UniFFI. It and `wartui-bindgen` are
  the only crates that name UniFFI.
- `crates/wartui-bindgen` — `uniffi-bindgen`, the binding's generator.
- `crates/wartui` — the clap CLI and the ratatui view. Depends on none of `wartui-ffi`,
  `wartui-mobile` and UniFFI.
- `crates/wartui-pager` — the front end for the WiFi Pineapple Pager. Names no `libc`, `ratatui`,
  `crossterm` or `clap`.
- `android/` — the Gradle root: `:wartui-core`, the AAR over the binding, and `:app`, the phone app.
- `ios/` — the Xcode project for the iPhone and iPad app: `Wartui`, over the binding's Swift package.
- `assets/DeadBearRacing` — Dead Bear Racing's brand files, outside the MIT license (`NOTICE.md`).
- `firmware/p4-bridge` — the bridge, on the device's P4. It plans the fleet.
- `firmware/p4-radio` — the device's C6: the Bluetooth host link and the WardriveESP service.
- `firmware/node` — the nodes: each sniffs its channels and reports over the node bus.
- `firmware/c6-loader`, `firmware/p4-c6-loader` — a factory board's first flash: the C6 half, and
  the P4 half in ESP-IDF C.
- `firmware/radio-image` — builds p4-radio for both images that carry it.
- `firmware/common` — chip-level code the firmwares share, on `esp-hal`. Its own workspace.

`wartui-bridge`, `wartui-core`, `wartui-app`, `wartui-mobile` and `wartui-ffi` compile for a
phone, and CI checks each rule the list names (`.github/workflows/wartui.yml`). Logic a
reflash would otherwise test lives in `wartui-proto`, where `cargo test --workspace` reaches it.

`docs/architecture.md` has each entry in full: its modules, its seams and what CI checks. Read
an entry before planning a change in it. `.claude/rules/engine-and-store.md` holds the
engine/runtime split and the store's rules.

## Invariants that are easy to break

These bite from a distance — from a file other than the one that owns them — so the reasoning
is here rather than only in a `//!`.

- **Nothing here is compatible with an earlier wartui, and that is the policy until 1.0.** No
  migration path is built for a fleet mid-upgrade and no code reads an older wire format to be
  helpful about it. Nothing decodes or drives a node on another major or minor: the P4 never
  assigns it and the host never records its sightings. Both identify it by the frozen heartbeat
  identity, and `wartui update-nodes` updates it, so update the fleet together. The node
  firmware's `version` in `firmware/node/Cargo.toml` is bumped on every change to what its image
  builds from, Markdown aside: before 1.0 a minor bump may break the wire, or change what the P4 and a
  node leave to each other, and a patch bump may do neither.
  `bus::NODE_VERSION` mirrors it, and `crates/wartui-proto/tests/integration/version.rs` fails
  when they differ. `firmware/p4-bridge`'s version follows semantic versioning instead, for the
  host link's unfrozen messages: a changed message's bytes is a major, a new message a minor, and
  a patch changes none. `link::BRIDGE_VERSION` mirrors it, `tests/integration/version.rs` fails
  when they differ, and `crates/wartui-proto/tests/link_messages.txt` holds every message's bytes,
  so a change without its bump fails a test.
  The node's `trial` sector layout, which one image writes and the next reads, is frozen with the
  bus's core (`crates/wartui-proto/src/ota/trial.rs`). **No version marker but
  `store::SCHEMA_VERSION` moves until 1.0**, whatever a layout does. `territories.db` is a cache,
  not a capture: `territory::SCHEMA_VERSION` names its shape and moves with it, and a file with
  another marker is deleted and filled again by the next refresh. The workspace version in the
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
- **No API key or excluded SSID reaches a log, at any level.** An operator attaches a log to a bug
  report, and an excluded SSID is often their home or office network. Any `?` field on a type
  that holds the keys or the list, or a toml error's own `Display`, which quotes the offending
  line, breaks this from a distance. → `crates/wartui-app/src/settings/mod.rs`, `ApiKeys`'
  `Debug`, `read_key`, `read_api_keys` and `TomlError`; `crates/wartui-mobile/src/settings.rs`,
  `KeysShown`'s `Debug`, since a masked key still shows part of it, and `SettingsIntent`'s, which
  prints neither a key nor an SSID; `crates/wartui-desktop/src/log.rs`, `UREQ_PROTO`
- **Operator keypresses are `Event::Command`, not methods** — a keypress and a heartbeat have to
  be ordered against each other. Only `c`, `p` and the waiting-for-GPS pop-up's `Enter` get that
  far, beside the `StopScan` a quit sends and the `SetGpsSky` the session sends as the GPS modal
  opens or closes (`wartui_app::session::Controls`); channels are the P4's.
- **`clippy::all` is denied workspace-wide, in every firmware too, and so is `unsafe_code`.** The
  host allows it on four functions, the Raspberry Pi firmware mailbox ioctl
  (`crates/wartui-desktop/src/health.rs`, `mailbox_call`), the kernel clock's synchronization
  state (`crates/wartui-desktop/src/clock.rs`, `kernel_clock`), setting `O_NONBLOCK` again on a
  serial port (`crates/wartui-desktop/src/serial.rs`, `update_status_flags`) and the adoption of a USB
  descriptor by its number (`crates/wartui-usb/src/fd.rs`, `adopt_vetted`, which `adopt` calls). `firmware/common` allows two more for the node's heartbeat and the C6's health, both PHY blob reads:
  the rail voltage (`health::vdd_mv`) and the die temperature (`health::die_temp_c`).
  `firmware/node` allows seven. Five keep its radio silent (`firmware/node/src/silence.rs`):
  starting Wi-Fi with no interface (`silence::receive_only`), reading the MAC's address filters
  back (`silence::holds`), stopping Wi-Fi (`silence::radio_off`), and the two functions the linker
  puts in place of the driver's (`__wrap_hal_mac_set_addr`, `__wrap_hal_mac_rx_set_policy`).
  Two calibrate its receiver again, which no crate offers (`firmware/node/src/calibrate.rs`): moving
  the PHY library's stored temperature and running its tracking (`calibrate::recalibrate`), and the
  function the linker puts in place of the library's I/Q step, to skip its transmit tone
  (`__wrap_phy_set_rx_gain_cal_iq`).
  `firmware/p4-bridge` allows two: the slice over its mapped PSRAM (`cache::map`) and the
  `DmaRxBuffer` impl that hands the host UART's receive ring to UHCI
  (`impl DmaRxBuffer for host_rx::Ring`). `firmware/c6-loader` allows two: esp-hal's flash erase
  (`Nor::erase`) and write (`Nor::write`), each behind a check that refuses the running slot
  (`firmware/c6-loader/src/flash.rs`). Avoid `unsafe` wherever a safe route exists. Any further
  `unsafe` — a new `#[allow(unsafe_code)]`, or a new `unsafe` block inside a function already
  allowed — is the
  user's decision, made in review, never a convenience, and committing it needs their approval
  first. An uncommitted experiment, such as a throwaway build that measures what a raw register
  access would buy, may add it freely, through per-function allows and never by relaxing the
  `unsafe_code` lint in a `Cargo.toml`. Check a diff for `unsafe` before committing it.
  `crates/wartui/tests/integration/unsafe_sites.rs` fails on any site or `unsafe` count not in its
  list, and on an allow without a `reason`, so a new site updates that list and this bullet in the
  same PR.

### By area

Every other invariant belongs to one area, and each area has a file. Each is enforced in one
place and explained there at length. The claim is in the area's file so an edit stops; follow
its pointer before changing the rule. Read an area's file before changing anything it covers:
its `paths` name the files.

| Area | Covers | File |
|---|---|---|
| The wire | `wartui-proto`'s formats, the node bus, the frozen cores | `.claude/rules/wire.md` |
| The fleet planner | assignments, membership, the Bluetooth pick, delivery | `.claude/rules/fleet.md` |
| The engine and the store | `wartui-core`: the pure engine, the store, positions, a run's scan start | `.claude/rules/engine-and-store.md` |
| The host link | finding and opening a device, `Ready`, serial ports, the P4's host queue | `.claude/rules/host-link.md` |
| Bluetooth | the C6, bonds, the Bluetooth host link, WardriveESP | `.claude/rules/bluetooth.md` |
| Updates | images on trial, `update-device`, `update-nodes`, release asset names | `.claude/rules/updates.md` |
| Firmware | the P4's cores, SD log and I2C, a node's radio, resets | `.claude/rules/firmware.md` |
| Held dependencies | `trouble-host`, the `esp-radio` set, `colorgrad` | `.claude/rules/dependencies.md` |
| The Pager | what a capture borrows from it, and its Wi-Fi source | `.claude/rules/pager.md` |
| Sighting sources | a phone's or the Pager's radios as sources: the feed, deduplication, the store's shape | `.claude/rules/sources.md` |
| Operator text | how a failure is worded on each front end, and where an error's own text goes | `.claude/rules/operator-text.md` |
| Design | the phone apps' Sketch documents: reaching them, which side is the record, who writes | `.claude/rules/design.md`, and § "Design" in `.claude/rules/android.md` and `.claude/rules/swift.md` |

## Conventions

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
- **A line a screen shows never holds an error's own text**: a stack's status, the OS's words, an
  HTTP client's or an exception's message. It says what failed and what to do, and the error's
  text goes to the log. → `.claude/rules/operator-text.md`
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
- Code follows its language's standards: `.claude/rules/rust.md` for Rust, tests and their names
  included, `.claude/rules/android.md` for Kotlin and the Android app, and
  `.claude/rules/swift.md` for Swift and the iOS and iPadOS app.
- All work happens on a branch and lands through a pull request; nothing is committed directly to
  `main`.
- An agent asks the user before merging a pull request, and merges only after a yes to that one. It
  asks once the PR is final: CI green, any bench done, the last commit pushed. It names any commits
  added since the last review. A task or an approved plan that includes the merge is not that yes,
  and neither is silence. A task written for another agent carries the same stop.
- Commit messages are clear and concise: an imperative one-line subject, then a paragraph explaining
  what was wrong and why the fix is shaped as it is.

## Handle what normal operation produces

Before writing code, a test or a doc line for an edge state, name the route that reaches it in
normal use. Find the route in the code that produces the state, not in the types that allow it.

A state with no such route gets no handling. Say so in one line, in the plan, the PR or the
review reply, and leave it. Prefer the design that needs no handling for it. Handling without a
route costs more than its lines: it reads from then on as a case every front end must cover.

These are not routes:

- **The operator does something deliberate with the hardware in the middle of an action.** The
  SD card is swapped between `wartui sd format` asking and the `y`. A node is moved to another
  slot, or swapped for another, while the carrier is powered: the wiring is in the way.
- **Something other than the app changes the device's firmware, or takes its carrier away, while
  the app holds it.** The phone's Scan model holds node marks beside 0 slots only after a held
  device restarts into firmware the app cannot read, or loses its carrier.

**A rare failure that is minor beside its cause gets one general path, and no more.** A
`wartui.toml` save fails when something like a full host disk is already failing the host in far
worse ways than a setting that did not save. The general failed-save case covers it. It gets no
handling for each cause, and no docs built around it.

These are ordinary, and are handled: a cable unplugged and plugged back in, a link that drops, a
device or a node that restarts or loses power, an update a front end runs and the restart that
follows it, a phone that suspends the app, a full or missing SD card.

The rule has limits:

- It is about states, not input. Bytes from the air, the wire or a file are arbitrary, and
  parsing them stays total.
- A capture is the system of record, and nothing here excuses losing one.
- It stops new handling. It does not ask for existing handling to be stripped.

**A review finding on an edge state is checked for its route before anything is done about it.**
That covers a finding from `/code-review` as much as one from a person, and the check is the
main session's. A finding with no route is reported as checked and declined, and the reply cites
this section by name.

A finding skipped because the build is a bench tool, not a production app, is declined for
another reason. Its write-up gives that reason, and says what a production app has to do.

## Delegating implementation

The main session plans, and an agent writes the code:
[`rust-developer`](.claude/agents/rust-developer.md) for Rust,
[`android-developer`](.claude/agents/android-developer.md) for Kotlin and
[`swift-developer`](.claude/agents/swift-developer.md) for Swift. Each starts without this
conversation's context, so hand it a self-contained plan: the files to change, the behavior
intended, the tests to add, and the `.claude/rules/` files that cover those files. A change that
crosses the binding gets a plan for each, Rust first, since the Kotlin and the Swift compile
against the generated binding. Review each diff before committing.

A plan asks for no handling of a state without a route in normal use
(§ "Handle what normal operation produces"). An agent that is handed one reports it back.

A plan for a SwiftUI screen names the native element each part uses. Search for it before
planning, as `.claude/rules/swift.md` § "UI" says, and name a custom component only with the
native options it ruled out.

A plan for a screen that has a Sketch frame names the document by its id and the frame by its
layer id, the two a Sketch tool takes. A share link may go beside them, never in their place.
The main session draws and changes the documents, and a developer agent only reads them
(`.claude/rules/design.md`).
