# Architecture

Every crate and firmware, module by module. AGENTS.md § "Architecture" has the one-line map.

## Host crates

- **`crates/wartui-proto`** — `no_std`, allocation-free wire formats and the parsing that goes
  with them: `bus` (the SPI transfers between a P4 bridge and its nodes, their acknowledgment, the
  slots, and the messages a node and the P4 exchange), `carrier` (the carrier board's I/O expander
  as the P4 reads it at boot, and the watches for a lost or dipped node supply), `calibrate` (which
  node the P4 has calibrate its receiver next, after any boot), `fan` (the carrier's lid fan: its duty, PWM wave and tach reading),
  `settings` (the records the P4 keeps its fan duty, channel pool, `wardrive esp` setting, SD log
  setting, planner, sparse node count and SD speed in), `bonds` (the Bluetooth bonds the P4 keeps for its
  C6, and their records),
  `host_owner` (who holds the P4's host queue: USB, a Bluetooth central, a phone or no one), `crc`,
  `beacon`, `hci`, `dedup`, `link` (the host link's frames and messages, their frozen core, the
  hand-laid `Ready`, and what the bridge firmware's version means), `radio_link` (the UART packets
  between the P4 and its C6, and their frozen core), `ble` (the GATT identity of the C6's Bluetooth host link, the id a host
  finds a bridge by, the UUID that says its pairing window is open, the address its set advertises
  from, and the rest of the phones' set after a silent central),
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
  description. Every line a transport gives the operator is in `reasons`, worded by the call that
  failed; the stack's and the OS's own words go to the log. Both transports are generic over the
  byte pipes in `pipe` (`pipe::Ports`, `pipe::Radio`), whose adapters are `wartui-desktop`'s,
  `wartui-usb`'s, `wartui-central`'s and `wartui-ffi`'s. Each `pipe::Radio` adapter hands Up's
  notifications to the driver through a `pipe::Inbox`, a fixed queue that ends the link when it
  fills. A Bluetooth stack that pairs on request is a `pairer::Pairer`: BlueZ in
  `wartui-desktop`, and `wartui-central`'s `CentralRadio`.
- **`crates/wartui-core`** — the headless half. Draws nothing, parses no arguments, and opens no
  serial port. It reads the host's health through an injected `health::HealthReader` and the
  disk's free space through an injected `space::FreeSpace`, which says when a capture ends itself,
  and a host GPS receiver's reader drives its `gps::Gps` from outside the crate, writing the rate
  and sky `Gps::wanted` asks for in the frames `receiver::host_config` builds: every dialect, u-blox,
  MediaTek and Airoha, the sentence set before the rate, on the receiver's port the host reads,
  capped by a serial line. It keeps the bridge receiver's navigation database between runs and
  writes it back at the receiver's power-up (`aid`, `engine/aid.rs`), through a directory the
  runtime alone opens. `territory` is the cache of
  WDGWars' territories, `territories.db`, apart from any capture: 1° tiles, each with when it was
  fetched, an import that replaces one region of whole tiles in one transaction, a trim that drops
  the oldest tiles under a cap, outside the regions its caller keeps, and a reader that takes the
  tiles and cells meeting a map view's box, both in one transaction, the cell under a point, and
  what the file holds: its cells, tiles and oldest tile's fetch. It fetches nothing and parses no
  JSON. `store` keeps each sighting with the `source` row that heard it, its `slot` only for a
  node's, and `freq_mhz`, the frequency a Wi-Fi sighting was heard on
  ([`sources.md`](sources.md) § "In the store"). A cell tower is a `cell_observation` row, its id
  from the same sequence. `cell` is a tower's identity, whole or none, and prints none of it.
  `export` is the WiGLE CSV: the fold of networks, and that of cells beside it (`export/cells.rs`).
  The store holds the file's shape and version (`store/schema.rs`), the rows each record becomes
  (`store/rows.rs`), the thread that writes them (`store/writer.rs`), the copy of the WAL back into
  the file (`store/checkpoint.rs`) and what was uploaded where (`store/uploads.rs`). `runtime` runs
  the engine for a capture, over a link or with none, and over a link for a watch, keeps the
  history of a capture's settings (`runtime/settings.rs`) and drives a fleet's update
  (`runtime/update.rs`).
  [`sources.md`](sources.md) is the design for the sightings a capture takes from other receivers
  than its nodes. `source` is its feed: a `SightingFeed` a host source pushes typed sightings
  into, bounded and never blocking, which `runtime::drive` drains into the engine as
  `Event::Source` and `Event::SourceState`, with `source::channel`, the channel a Wi-Fi frequency
  names, which the phone's and the Pager's Wi-Fi sources share, and `source::sim`, the three
  simulated sources `--sim` runs, 6 GHz Wi-Fi, Bluetooth and cell towers. The engine records
  a source's sightings (`engine/source.rs`), places each where the host was when it was heard, from
  the last half minute of fixes (`engine/history.rs`), deduplicates them in a table per source
  (`engine/dedup.rs`), and asks the fleet for Wi-Fi alone in a run whose Bluetooth a source has
  (`engine/scan.rs`). `engine/deaf.rs` judges each node's channels from its `Listen` records,
  in windows for as long as the run lasts, counting dwells only while the device moves
  (`engine/motion.rs`, the last minute of positions), and asks a node deaf on one, once per run, to
  calibrate its receiver again, spaced from the calibrations the bridge asks for after a boot;
  `store` keeps each verdict as a `deaf_pair` row, each node's answer to either, or why the run got
  none, as a `calibration` row, and each power-cycle the bridge answers as a `power_cycle` row.
  `wifi_band` shares export's frequency ranges; the engine keeps fixed-memory approximate
  distinct-BSSID estimates per recognized band for each session, counting the sightings the overall
  estimate counts (`engine/heard.rs`).
- **`crates/wartui-app`** — the headless app layer a phone binds to, and the TUI too: `settings`
  (the schema of `wartui.toml` and its rules, with two seams to where they are kept: `SettingsStore`,
  one text, for a desktop and the Pager, and `ValueStore` with `SecretStore`, a value for each
  setting, for a phone (`settings/values.rs`), where a value that cannot be used costs that setting
  alone; `Settings`, the one path that saves them, with a capture running or none,
  and `settings::form`, the settings screen's rules, its seeds, steps, locks and edit, which every
  screen drawn in Rust shares) and `session` (assembles and runs a capture for `run`, `bench` and a
  phone alike, follows it, saving the bridge and the link and asking for the bridge receiver's sky
  lists whether or not a view draws, and gives the link back, open, with what the capture counted
  (`view::CaptureStats`), when it stops; with no link it runs a capture from the host's own sources
  ([`sources.md`](sources.md) § "A capture with no device"); its `Controls`
  hold the capture's receivers on a host port, and set their rate and sky) and `watch` (a
  session with no capture: a bridge and its nodes shown before a scan starts, with no file created,
  a scan found running stopped once per connection, and the link given back, open) and `ops` (what a
  front end asks a bridge outside a capture: the wait for its `Ready`, a status read, a setting sent
  and read back, the pairing window, the bonds cleared, a power-cycle, every node
  restarted at once, a format, the SD log's files
  listed, read through a window of requests and deleted, the scan started, a Bluetooth pairing made
  over a `Pairer` and proved over the link (`ops/pair.rs`), and the link parked between captures,
  read so nothing backs up; typed, handing each fault the bridge reports to the caller, and refusing
  an incompatible bridge alike) and `view` (what a fleet view shows of a
  snapshot, decided once as plain data: the faults and their order, an incompatible bridge first,
  the notes, a bridge a minor apart among them, each node's state, the planner, the receiver and a
  phone's location feed, each host source's state and counts by its kind and radio, never its
  own name, whether the run was started with Bluetooth, the overall and per-band Wi-Fi estimates,
  the Bluetooth estimate and the cells', counted apart, the settings in
  force and the bridge's answers to a power-cycle and a
  format; beside it `receiver_rate`, the receiver's fix rate for the TUI's and the Pager's GPS
  screens) and `export` (a capture written as a
  WiGLE CSV, and what a report calls its nodes) and
  `upload` (a capture sent to WDGWars and WiGLE: each site's body and its record, the operator's
  consent, the send, which ends once the site queues each part, and `upload::batch`, one capture
  or every capture not yet uploaded taken from prepare to each site's outcome: one prepare at a
  time, the ticketed confirm, cancel and stop) and `follow` (a capture's trail for a map, the phone's and the Pager's: one
  task reads it through `wartui_core::trail` while the map is visible, a connection per read, the
  running capture every two seconds and once more at the stop, and publishes it on a watch channel
  by epoch and rev) and `territory` (WDGWars' territories near the map: one region of whole 1°
  tiles, at most 8 a side, fetched gzipped and imported into `wartui-core`'s territory database as
  the body arrives, never held whole, then the file trimmed to its cap beside the map view's
  tiles; the pure plan of which tiles are due and which region a map view asks for next;
  `territory::step`, one blocking step of a map view's fetch, plan then fetch, the backoff and
  refresh timings the phone and the Pager share, and `step::keep`, the keep for offline job both
  run: the circle fetched region by region, its progress and how it ended; and `KeepPlan`, KEEP FOR
  OFFLINE's pure plan: the tiles meeting a circle, those due packed into regions nearest first, and
  the whole circle as every fetch's trim `keep`) and `openfreemap` (OpenFreeMap's terms for a keep
  for offline, quoted, as the tile and byte caps the phone and the Pager share, and the counting of
  a circle's tiles: its box, clamped to Web Mercator and never across the antimeridian, and the top
  zoom that fits the tile cap; and the kept areas' rule both front ends follow, at most
  `KEPT_AREAS`, `place` saying whether a keep adds an area or replaces the near one or the oldest)
  and `http` (what the site clients share, the uploads' and the territories': the agent, which
  the Pager's street tiles use too as `wartui_app::agent`, the sending of a file, which counts its
  bytes as they go, the reading of an answer, WDGWars' statuses and `SiteError`) and `update` (the
  nodes and the bridge updated over the link: the app-only
  images and their checks, a release's image fetched against its `SHA256SUMS` and the release
  cache pruned to the build's own tag, the offer of what one UPDATE brings up to date, the device
  first, the node plan and its fleets, and the bridge's update, stopped with `Abort` while it sends
  and read from `Ready` across its reboot) and
  `position` (the position chain's tiers in their order, and whether the scan waits for a fix, for a
  desktop and a phone alike) and `capture` (what a capture is named, the captures in a
  directory, newest first, as rows of size, start, last upload per site, test data and exports,
  their deletion with their exports, and one written as a WiGLE CSV, beside it or into a directory
  the front end names) and `disk` (core's
  `FreeSpace` over `statvfs`, for the directory a capture goes in) and `zone` (the local time, the
  only reader of the system's time zone: on Android, by the time zone module's rules rather than the
  system image's, and on OpenWrt, by the rule in `/etc/TZ`). It words nothing for the operator, and
  names no desktop I/O and no terminal.
- **`crates/wartui-mobile`** — the app core the Android and iOS apps share, over `wartui-app`:
  `flow` (the stages from no bridge to a capture's summary, with a device or from the phone's own
  radios, and to an update and back, and the pure step from a stage and an event to a stage and its
  effects), `app` (`App`, the one task that holds
  the link, the watch, the capture or the update, runs the effects and publishes a numbered
  `AppModel` on each change; the only module that spawns, runs the Captures tab's one delete,
  share or upload at a time, and spawns the map's follower beside its task and an update's
  download and task), `update` (UPDATE's work: the release's device and node images downloaded
  into the app's data directory and pruned to the build's tag, and the task that holds the link
  while the device updates, through `wartui_app::update::bridge`, then the nodes, through
  `wartui_app::update::nodes`, and gives it back; an incompatible device's problem offers it too,
  on a link the update opens to that device), `map` (the Map tab's
  model, and the trail `wartui_app::follow` publishes, streamed by `App::next_trail` as deltas
  named by epoch and rev; and `map::territory`, the WDGWars territory overlay's pure state, which says
  when the camera's view asks `wartui_app::territory` for a region, one fetch at a time on `app`'s
  job channel, publishes the draw, merge, tap and last tile zooms, reads a tapped cell on the same channel
  and, while no view's fetch may start, what is stored in view, words its state, age, failures and
  selected cell, and runs SAVE FOR OFFLINE in the same slot:
  `wartui_app::territory::step::keep`, which fetches the circle around `here` region by region,
  its progress, how it ended and what the cache holds worded in the model;
  `App::territory_tile` gives a front end's map the overlay one web-mercator tile at a time,
  outside the task and on the map's own threads: `map::territory::tile` reads the tile's cells and
  stored 1° tiles, merges, grids and clips them, and `map::territory::tile::mvt` writes them as a
  Mapbox Vector Tile; `map::streets`, keeping
  the map's street tiles for offline use: the box and zooms planned within OpenFreeMap's limits,
  counted by `wartui_app::openfreemap`, whose caps it re-exports under its own names,
  the order the phone's MapLibre download runs from, with the region it replaces by
  `wartui_app::openfreemap::place`, and its progress, how it ended, and the areas the phone holds,
  their total and what a keep here does to them, worded; and `map::locate`, the wait for a position both keeps share), `scan`
  (the Scan tab's model, built purely from the stage, the link, the `View` and the phone's radios,
  each scan type's Start lock and a line per host source among it, the cells of a run with a cell
  source, and the stopped capture's summary, from its `CaptureStats`),
  `source` (`PhoneWifi`, `PhoneBluetooth` and `PhoneCell`, the phone's Wi-Fi,
  Bluetooth and cell scanners as a capture's sources: each a handle
  the phone's adapter pushes into for the app's life, which installs a fresh `SightingFeed` as a
  capture started with its switch on starts and clears it as the capture ends. The switches are
  `SettingsIntent::SetPhoneWifi`, `SetPhoneBluetooth` and `SetPhoneCell`. The first checks each
  result's BSSID and band and reads its channel from its frequency with
  `wartui_core::source::channel`. The second checks each address and signal, and runs only in a
  capture started with Bluetooth, whose Bluetooth it then has in place of the fleet. The third keeps
  a cell with a full identity and a signal, and runs in a capture of either scan type), `device`
  (the Device tab's model: finding and connecting a device, one problem named by its cause with a
  remedy, which stands beside the devices the phone lists when a survey's scan wanted location, the
  device, node and receiver cards, and UPDATE's offer, progress and outcome, built purely), `captures` (the Captures tab's cards, what each
  locks and why, and an upload's model worded from the batch's stage), `shares` (the WiGLE CSVs built
  for a share, each in a new directory under the temporary directory's `shares/`, and the sweep that
  removes those over a day old), `scan_budget` (the phone's
  radio held to four scan starts per 30 s, through `pipe::Radio::scan_slot`), `link`
  (a link opened over the phone's radio, the USB ports it offers or the simulator, whether it is
  held to one device, and the wait for the bridge in rounds), `picker` (`DevicePicker`, the
  platform's own device picker, which `app` runs in place of a survey where the OS pairs a device
  there, as iOS does),
  the intents a tap sends, a model per tab, and `wording`, the phone's words for what the `View`
  carries, in the terminal's terms, each `match` naming every variant so a new fault fails to
  compile there until it is worded. `host` says what the app runs on, given at start, and a line that
  names it takes its noun from there: phone, iPhone, iPad or tablet. A failure is worded by what
  failed, and no line shows a stack's own words: they go to the log where the failure is reported.
  It names no UniFFI, which CI checks (`.github/workflows/wartui.yml`), so the binding stays the one
  crate that does.
- **`crates/wartui-desktop`** — what only a desktop does, under those seams:
  `serial::SerialPorts` (`pipe::Ports`) on `serialport`, `gps` (the puck reader thread and its
  search, which feed a core `Gps`, write nothing while searching and write the port they settle on
  its rate) and `discover` (which ports the search listens to and what
  counts as a receiver), `radio::BleRadio` on btleplug, with a task that reads a link's
  notifications into its `pipe::Inbox` for the driver (`radio::incoming`), `bluez` (BlueZ's
  pairing calls, and the `Pairer` over them that `wartui bluetooth pair` runs the flow on),
  `health` (the Raspberry Pi
  reader), `config` (the `wartui.toml` file, the desktop's `SettingsStore`, and `state_dir`, where a
  front end keeps fetched images and the GPS receiver's saved databases), `clock` (whether the
  host's clock may be given to the GPS receiver), `log` (the `--log-file` a front end writes,
  and its cap on ureq-proto's lines) and `Terminate` (the stop signals a front end exits cleanly
  on: `SIGTERM`, `SIGHUP` and `SIGINT`). It is the only host crate that names
  `serialport`, `btleplug`, `dbus` or `libc`, so `wartui-bridge`, `wartui-core`,
  `wartui-app`, `wartui-mobile` and `wartui-ffi` compile for a phone. CI checks on every PR that
  none of the five depends on those crates or on `wartui-central`'s Bluetooth stack, and builds all
  five for `aarch64-linux-android` and `aarch64-apple-ios` (`.github/workflows/wartui.yml`).
- **`crates/wartui-usb`** — the USB devices wartui drives itself over usbfs, in two halves.
  `FdPorts` (`pipe::Ports`) is a userspace CDC-ACM driver for the bridge's CH343 over a USB
  descriptor the OS handed over, since Android gives an app no serial ports. `wartui-ffi`'s
  `UsbPorts` is its caller. `UsbHci`, on Linux alone, is a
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
  (`BondStore`). While a link is up it can listen beside it, for a capture's Bluetooth
  (`CentralRadio::listen`), its scan ended before the next connect (`src/scan.rs`). Its
  tests join it to a TrouBLE peripheral over two virtual controllers
  (`tests/support`). It is the only host crate that names `trouble-host`, and no phone crate depends
  on it. `wartui-pager` runs on it over `UsbHci`, as its bench check does, `examples/link.rs`.
- **`crates/wartui-ffi`** — the library a phone app loads: `wartui-mobile`, the app core, through
  UniFFI, for Kotlin and Swift, and what the phone gives it. `App` (`src/app.rs`) is the app core,
  which a phone app drives with intents and draws from its models, the Device tab's UPDATE included
  and SAVE FOR OFFLINE (`MapIntent.keepOffline`, which the Settings tab's save-for-offline box
  sends from its REFRESH, and `cancelKeepOffline`) and keeping the streets for offline use
  (`MapIntent.keepStreets` and `cancelKeepStreets`, the model's `streets.order` for the phone's
  download and the region it replaces, its reports back as `streetsProgress`, `streetsEnded` and
  `streetsHeld`, every area the phone holds, and the model's `streets.areas`, a row each by the
  region's id, which the phone removes itself), and asks
  for the territory overlay's vector tiles with `territoryTile`, which blocks the map's thread that
  calls it. It carries nothing else an app
  calls but the phone's side: the radio, the USB port, the settings stores, the location and
  health feeds, the Wi-Fi scanner (`WifiFeed`, over the app core's `PhoneWifi`: a scan's results
  with their security on the node's ladder, the scanner's state, and whether a capture wants it
  scanning), the Bluetooth scanner (`BluetoothFeed`, over `PhoneBluetooth`, the same for the
  advertisements heard), the cell scanner (`CellFeed`, over `PhoneCell`, the same for the cells
  heard) and the log. `AppConfig.dataDir` holds what the app keeps that is not a capture: the
  territory cache `territories.db`, and UPDATE's release images. `AppConfig.form` and
  `AppConfig.platform` say what the app runs on, for the words its lines use. The crate and its
  generator are the only crates that name UniFFI: the app's types stay free of it and cross as remote
  declarations here, which repeat each field list, so a field added on one side only fails to
  compile. It holds no hand-written `unsafe`. Everything it spawns runs on its one tokio runtime,
  and no exported function blocks on it. A call into the phone's code returns at once and fails as
  a value, so the phone's Bluetooth stack answers each request later, by its id (`src/radio.rs`,
  an adapter under `pipe::Radio`'s contract). A phone whose OS pairs in a picker of its own hands
  that over with the radio, as a `PickerDriver`, and says when the devices set up there
  change. `UsbPorts` (`src/usb.rs`) is the phone's USB port: the phone hands it a descriptor,
  `wartui-usb`'s `FdPorts` drives the device behind it on Linux and Android, and the app core opens
  it as a `pipe::Ports`. `smoke/run.sh` drives the app core through the generated Kotlin and
  Swift: an update of a fleet behind from a release served on the machine, a capture, its share as
  a CSV and its upload refused as test data, a connect over a loopback radio, and, from Kotlin,
  settings whose excluded list cannot be read
  (`crates/wartui-ffi/README.md`). `package/build.sh` makes what an app depends on,
  an Android AAR (`:wartui-core`, in the Gradle project at the repository's `android/`) and the
  Swift package in `swift/` over an XCFramework, each with a test that runs on an emulator or a
  simulator. Nothing generated is committed.
- **`crates/wartui-bindgen`** — `uniffi-bindgen`, the generator that makes the binding's Kotlin and
  Swift, on `wartui-ffi`'s `uniffi`. It reads the built library and `uniffi.toml`, so it depends on
  nothing of the binding's, and building it for the host compiles none of that stack.
- **`crates/wartui`** — clap CLI (`run`/`export`/`analyze`/`upload`/`sniff`/`status`/`reset`/
  `power-cycle`/`fan`/`channels`/`sd`/`sd-log`/`scan`/`ports`/`flash-nodes`/`update-device`/
  `update-nodes`/`bluetooth`) and the ratatui view. `sd log [on|off]` reads or sets the SD log,
  `sd files [pull|delete]` lists, copies and deletes its files over the link, and
  `sd-log <PATH>... [--verbose]` prints its files as text. CI checks on every PR that
  `wartui`, on every target, depends on none of `wartui-ffi`, `wartui-mobile` and UniFFI
  (`.github/workflows/wartui.yml`).
- **`crates/wartui-pager`** — the front end for the WiFi Pineapple Pager: a library and the
  `wartui-pager` binary, which draws `wartui_app::view::View` on the Pager's 480×222 screen with
  `pagerctl` and is steered with its buttons, over USB or Bluetooth, with no device or against the
  simulator (`--sim N`), and run on the device by `payload/payload.sh`. The live Map carries a bar
  of the drive's stats.
  `screen` lays out each screen as plain data and `ui` moves between them, both pure, the Map
  included: `ui` tells a tap from a hold by the input's own times, and `map` is its camera on Web
  Mercator, whole zoom steps in one range, and the trail projected once per publish of
  `wartui_app::follow`, which the loop runs only while the Map is up; `pace`, pure, holds a Map's
  redraws to `[pager] map-refresh` as the position moves, ahead of the layout, while a button's draw
  at once, and the loop reads Map on Home's receiver at the same rate; `territory` draws WDGWars'
  territories on every Map while a key is set and `[pager] territories` allows: its `Overlay`, pure,
  says when the view asks for a read of the cache and for a fetch through `wartui_app::territory`,
  one at a time on blocking threads that report to the loop, and a read projects the cells in
  `map`'s pixels once, refusing past a cell cap the paint budget sets; `streets` draws
  OpenFreeMap's vector tiles on every Map while `[pager] streets` allows: its `Streets`, pure, says
  which of the screen's tiles to read from the saved tiles and which to fetch, one of each at a time
  on blocking threads that report to the loop, holds one failed tile or, with no host reached,
  every fetch, and keeps the last 32 decoded, with a save guard that drops a fetch's tile once the
  streets turn off, and reads a tile from the saved tiles, then from each kept area, newest first;
  `kept` holds the areas kept for offline use apart from the saved ones, up to five, a directory and
  a record of its center, radius and keep time each, which a keep writes to a directory of its own
  and puts in place, as a new area or over the one it replaces, only once it ends kept or at the
  byte cap; `mvt` reads a tile's
  protobuf by hand, and checks one for a keep without projecting it, `tile` keeps the layers and road classes the zoom draws and projects them once
  in `map`'s pixels, each line simplified to within a pixel, `cache` keeps the tiles gzipped in the state directory under a cap, evicting the
  least recently used and never a kept tile, and `fetch` asks the host through `wartui_app::agent`, logging each request's
  kind and host alone; `screen` draws them in integers, water as merged spans under the
  territories' fills and the roads over them, within an item budget that a view past it keeps by
  trimming whole tiles, the farthest first, held while the view holds; `keep` keeps the streets and
  territories around the map's center for offline use, whatever the screen: the streets' plan
  within OpenFreeMap's caps, by zoom then distance, the blocking job that fetches it three tiles
  at a time, on workers that fetch and check while its own thread saves, into `streets::kept`,
  which area it adds or replaces, refused with less free space than a
  capture's reserve and a whole keep, and the pure `Run` that orders the territories' job, which holds the
  territory overlay's one request, before the streets', its jobs run by the loop on blocking
  threads, and Saved areas, a page off Save for offline, lists the areas and removes one after a
  confirm, never while a keep runs; `steer` does what a button
  asks of the capture through its `Controls`; `capture` starts and stops it, in
  `/root/loot/wartui`, over a link, the simulator or, on the Pager's own radios alone, no device
  (`Over`, `docs/sources.md` § "A capture with no device"), and reads a GPS receiver on the USB-A
  port, for a capture or for Map on Home, which has none; `pineapd` holds the steps that move Hak5's
  `pineapd` off that port and narrow its 6 GHz radio to 6 GHz, uncommitted; `adapter` runs them for
  every capture and for Map on Home, and borrows the Pager's Bluetooth adapter from Hak5's `blue5`
  and the kernel over Bluetooth, through a helper process that gives everything back on any exit,
  and changes the Pager through one seam, `shell`; `pairing` runs the app's pairing flow on it;
  `lights` turns the view into the status LED and the vibration motor; `awake` keeps the screen on
  as `[pager] screen` says, from launch, by waking Hak5's daemon over its socket, its rules pure and
  its backlight behind `Panel`; `source` reads `pineapd`'s recon from the same daemon with `GET`
  requests into a `SightingFeed` while `[pager] wifi` is not off, every band `pineapd` hears in
  either mode, asking `iw` whether a radio that is on hears 6 GHz, to say when none does, and
  changing nothing on the Pager, its paging and security mapping pure
  (`source::recon`, `source::security`) and its rules stepped on a clock the caller
  gives (`Poller`), and while `[pager] bluetooth` is on takes a
  WiFi + BT capture's Bluetooth from the Pager's adapter (`source::bluetooth`): over USB and with no
  device what `blue5` hears, from the same daemon (`source::blue5`), and over Bluetooth what
  `wartui-central` hears beside the link, the daemon's client and a reader's rules shared
  (`source::daemon`), and which entries are new to a run and how far a poll reads shared by the two
  that read the daemon's lists (`source::window`);
  `device` gives the `Pager` to a paint thread and reads its buttons' presses and releases on
  another; `wording` is its
  own, in
  the TUI's terms and the atlas's characters, and words a failure by what failed, with no stack's
  own words, which go to the log where the failure is reported; `captures` runs an export on its own thread and
  words its page, over `wartui_app::capture`, and `upload` sends the loot's captures to WDGWars and
  WiGLE: it runs `wartui_app::upload::batch`'s jobs on threads that report to the loop, and words
  the batch's stage. Its font is an embedded atlas that `tools/pager/fonts.sh` builds. Its
  licenses page, from Settings on Home, shows the payload's `licenses.txt`, which
  `tools/pager/package.sh` writes from `licenses.txt`, kept by hand, and the Rust crates' notices
  (`crates/wartui-ffi/package/licenses.sh --pager`); the loop reads it as the page opens. It names no `libc`, `ratatui`, `crossterm` or `clap`, which CI
  checks for 32-bit MIPS (`.github/workflows/wartui.yml`).

## The phone apps and the brand files

- **`android/`** — the Gradle root. `:wartui-core` is the AAR over the generated binding, with
  its emulator test. `:app` is the phone app, `racing.deadbear.wartui`. Package `appcore` is its
  one boundary to the binding: `AppCore`, the seam its ViewModels hold, over `CoreHandle`, the
  binding's `WartuiApp` as an interface, whose numbered models `ModelRepository` follows into a
  `StateFlow`; `WartuiApplication` builds them once per process. `ui/shell` is the five-tab shell,
  `ui/scan` the Scan tab, `ui/device` the Device tab (finding and connecting a device, its card
  and the device settings page its gear opens, with the device's staged rows and its pairing, its nodes and its receiver, and a debug build's
  simulator), `ui/map` the Map tab (the trail the core streams, followed by `TrailFollower`, and
  the WDGWars territories, whose revision and zooms `MapViewModel` passes on and `MapBinder` sets on
  a `MapSurface`; its one implementation, `MapLibreSurface`, draws them as a vector source whose
  tiles MapLibre asks for by a URL that `TerritoryCalls` answers from the core, on no network.
  `TerritorySwap` replaces them at each revision without a blank, through `TerritoryLayers`, and
  `OnlineHold` keeps MapLibre asking for them with no network, through `MapConnection`, and hears a
  network return, on which `FailedStreets` has the street tiles that failed asked for again, and for
  a minute those that still fail, through `StreetsLayers`, since MapLibre does not ask for a failed
  tile again while it stays in view. The three name no MapLibre type, and `MapLibreTerritories`,
  `MapLibreConnection` and `MapLibreStreets` are their MapLibre halves. The street tiles come from
  OpenFreeMap through an OkHttp client whose `wartui-map` log line names each request's kind and
  host, never its tile), `ui/settings` the Settings tab (the
  phone's settings, the way to the device settings page, the map page, the API keys, the excluded SSIDs and the
  licenses: `res/raw/licenses.txt`, kept by hand, then the Rust crates' notices the AAR carries as
  an asset (`crates/wartui-ffi/package/licenses.sh`), in a lazy list),
  `ui/captures` the Captures tab (each capture's card, its share, save, delete and upload,
  whose yes is the upload sheet's UPLOAD alone); the app's emulator tests run a simulated scan by
  touch (`AppScanTest`), then list its capture, open its share sheet and delete it
  (`AppCapturesTest`), never
  uploading, load the Map tab's grid style (`MapTabTest`), type in the Settings pages' fields
  (`SettingsFieldsTest`), and swipe, press back and tap outside the kit's bottom sheet, which
  refuses all three while undismissable and takes them after, and opens whole, with no half-open
  stop (`WartuiSheetTest`).
  Package `gatt`'s `GattDriver` is Android's Bluetooth as the binding's `RadioDriver`, which
  `WartuiApplication` starts the core with, its work on one coroutine queue (`CoroutineSerial`).
  It meets Android only through `gatt/Stack.kt`, so its tests run the adapter contract against a
  scripted phone (`GattDriverTest`, `Fakes.kt`). Package `platform/permissions` is the permission
  gate a ViewModel asks, its rules over a platform interface the project owns, and the system's
  own screens. Its `SystemPrompts` is the one lock every system prompt of the app takes, Android's
  USB dialog included, since a prompt opened over that dialog leaves it out of reach. Its
  `LocationPrompter` asks for location only on an operator's action that needs it (Start, Start
  without a fix, opening the Map tab, keep for offline's REFRESH, and finding a device or connecting
  one over Bluetooth), never at launch and never on a
  model change: a device connects at launch and wants location with nobody having acted. It,
  `NotificationPrompter` and `BluetoothPrompter` share `PermissionPrompter`, which says why before
  Android's dialog. Connecting over Bluetooth asks for Bluetooth, then for location once it is
  granted, since Android gives a search for the device no results without it. Package
  `platform/usb` is the phone's USB port: `PlatformUsbGate` asks for the device, hands its
  descriptor to the binding's `UsbPorts` through `PortsSink`, detaches it as the cable goes, and
  attaches a replugged one by itself while the app core's link is over USB. It meets Android only
  through `UsbHost` (`AndroidUsbHost`), and which device is on the port is its state, never the model's. The host numbers each plug (`PlugNumbers`), since Android
  may give a replugged device the id it had. `UsbAutoConnect` connects a device Android already lets
  the app use, once a plug, while no device is connected, and asks for nothing. A capture
  with no device holds a plug back until its summary is done. The other adapters
  the core starts with each sit behind an interface the project owns, so their rules run in JVM tests:
  `platform/location` (`LocationPump` feeds `LocationFeed` from the platform's `FUSED_PROVIDER`,
  GPS where a phone has none, with no Google Play services library), `platform/store`
  (`DataStoreSettingsStore`, each setting a value in a DataStore file of its own, whose damaged file
  is replaced by one that marks the excluded list unreadable; `KeystoreSecretStore`, each API key in
  a file sealed by a Keystore key; and `SettingsGate`, which starts one core off the main thread) and `platform/health` (the battery, into
  `HealthFeed`). `platform/files` takes a capture's files off the phone: the share sheet over the
  `FileProvider`, and the Storage Access Framework's pickers for Save to, so the app asks for no
  storage permission. `platform/prefs` keeps the phone's own preferences, which Rust never stores,
  in DataStore, and sends the core the operator's units, `phone Wi-Fi`, `phone Bluetooth` and
  `phone cell` (`PhoneSourcesSync`), the streets switch (`StreetsSync`) and the territory overlay's
  preferences.
  Package `source` is the phone's Wi-Fi, Bluetooth and cell towers as a capture's sources, each a
  pump over a scanner interface that names no Android type and a sink over the binding's feed
  (`SourceSink`).
  `WifiPump` scans through `WifiScanner` (`AndroidWifiScanner`) while the core's `WifiFeed` reads
  scanning, at Android's throttled pace when it holds, pushes each result once, and reports its
  state; `securityOf` maps Android's security description onto the node's ladder. `BluetoothPump`
  scans through `BluetoothScanner` (`AndroidBluetoothScanner`) while the core's `BluetoothFeed`
  reads scanning: it reports running only once a scan has heard something, so the
  operator sees a scan that hears nothing, starts at most one scan in 30 s, restarts each after 4 minutes, before
  Android slows it, and pushes in batches, never a device bonded to the phone. `CellPump` asks
  `CellScanner` (`AndroidCellScanner`) for the cells the modem hears every 2 s while the core's
  `CellFeed` reads scanning, one request at a time, pushes each once per stamp, and reads waiting
  after 10 s with no answer. On a phone with no cellular radio there is no `CellFeed` and no
  `CellPump`. `platformCell` maps the values of Android's cell types, and
  `PlatformCell` prints no identity. `CaptureBluetooth`
  keeps, from the START tap, whether the capture takes its Bluetooth from the phone, so the Scan tab
  can offer ALLOW BLUETOOTH whatever the switch says since. `platform/map` owns
  MapLibre's tile database, every call to it
  behind `OfflineRegions` (`MapLibreOfflineRegions`), so its rules run in JVM tests. `KeptStreets`
  is its one owner, so a keep's download and a clear never overlap. It holds the saved streets,
  the ones the map has shown, up to the operator's choice of 50, 100 or 200 MB (100 by default),
  and the kept streets, up to five areas, an offline region each that a streets keep fetched. As
  `StreetsKeeper` it runs the download each `MapModel.streets.order` asks for, in the app's scope,
  within OpenFreeMap's terms: the order's parallel limit on OkHttp's dispatcher, its byte cap less
  the requests in flight, checked as MapLibre reports its bytes, once per batch of 64 resources. It
  reports its progress, its end and every area the phone holds, and each region's metadata holds
  the tiles planned, the top zoom, the order's center, radius and time, and whether its keep
  finished. The core places each keep and names the region it replaces in the order's `replaces`;
  `KeptStreets` only obeys it. A keep downloads its region beside the kept ones and deletes the one
  named only once it ends kept or capped, never another; a failed or canceled keep deletes its own,
  and every area stays. `remove` deletes one area on the operator's confirm, never while a keep
  runs. A region is marked finished in its metadata when its keep ends kept or capped, and an
  unfinished one left behind, as by a killed app, or one whose metadata holds no center, is deleted
  at the next measure. The region names the streets' style by a URL in a reserved domain,
  where the style is stored first: MapLibre's offline download stalls on an `asset://` style. The
  ambient cache's cap is the saved streets' size plus the kept streets' bytes, and a running keep's
  byte cap on top, since MapLibre counts its regions against it. `MapPrefsWatch` sets that size and MapLibre's error lines, a
  switch off by default, and deletes both whenever "streets on the map" is off; the Map tab
  deletes them again each time its grid style loads, after any street tile still in flight. The
  Settings tab's map page holds those settings, a button that clears both, and the streets' keep
  for offline. What the phone holds of the kept streets is read once MapLibre is set up and when
  that page opens, never at start, so a start that shows no map loads no MapLibre. A keep
  fails only after 30 s with no progress, failed requests or not, since MapLibre retries a failed
  one on its own. Only the keep sets a region's observer: MapLibre keeps one per region, so a
  region listed to read what the phone holds sets none.
  Package `service` keeps a capture alive with the screen off: a foreground service that follows
  `wants.keepAlive`, its types worked out from the grants held and whether the link is over USB,
  with the capture's notification and a partial wake lock, and the buzz when the link to the device
  drops during a capture. The service holds no capture state, and its rules run in JVM tests behind
  interfaces the project owns. The phases of #511 bring the rest of the app. `:app` signs every
  debug build with the committed `app/debug.keystore`, Android's public debug credentials, so a
  debug APK from any machine or from CI updates the last in place (`android/README.md`).
- **`ios/`** — the Xcode project, `Wartui.xcodeproj`, for the iPhone and iPad app, on iOS and
  iPadOS 27 and in the Swift 6 language mode. Target `Wartui` is the app, `racing.deadbear.wartui`,
  in SwiftUI. It links `WartuiCore`, the Swift package over the binding at
  `crates/wartui-ffi/swift`, so `crates/wartui-ffi/package/build.sh ios` runs before the first
  build. `WartuiTests` holds its unit tests and `WartuiUITests` its UI tests, both in Swift
  Testing. Each target's directory is a folder the project follows, so a file added on disk joins
  its target. `Core/` is the seam over the binding: the `AppCore` protocol and `BindingAppCore`
  over the binding's object, `BindingLaunch`, which opens the settings and starts the core,
  `SettingsGate`, which has it start one core and no more, `AppStore`, the
  observable model every screen reads and sends intents through, and the system log. The core gets
  no location, health or USB. `Bluetooth/` holds what it reaches a device over: `BluetoothDriver`, an
  actor that is both the binding's `RadioDriver` and its `PickerDriver`. Its executor is the one
  queue CoreBluetooth and AccessorySetupKit call back on, so the core's calls and iOS's events run in
  the order they came. It reaches both through protocols, `Central` and `AccessorySession`, and its
  tests script each. `AccessoryIds` keeps each device's two octets, which iOS does not list. `Stores/` holds the two stores the binding asks for: the
  settings in the app's `UserDefaults`, a value for each, and each API key in a Keychain item that
  stays on the device. The captures go under Application Support, which the phone's backups
  hold, since a capture cannot be made again. Two more places are left out of the backups. The
  territory cache and the downloaded firmware images go under Library/Caches, since both can be
  downloaded again. The system purges that directory: Apple's File System Programming Guide says it
  does so when disk space is very low, and never while an app is running. A share's and an upload's
  temporary files go in the system's temporary directory. The launch argument `-WartuiStore
  scratch`, in debug builds alone, gives the core directories, a defaults suite and a Keychain
  service of that launch's own. `Shell/` holds the five tabs, Device, Scan, Map, Captures and
  Settings, `ActionScreen`, the frame of a screen with buttons, and `ValueRows`, a card's labeled
  values. `Device/` holds the Device tab: `DeviceAction` names each phase's buttons and the intent
  each sends, and the cards draw the paired devices, a connect under way, why one failed, the
  device, its nodes and its GPS receiver. `CarrierPlace` puts each node in its slot, for this
  tab's tiles and the Scan tab's pips. `SkyWatch` tells the core when the receiver's satellites
  are on screen. `DeviceTab` puts the connected device's screen and a node's (`NodeScreen`) side by
  side at a regular width, and pushes the node's over the device's at a compact one. `NodeChoice`
  holds which node is open. The tab also presents `DeviceSettingsSheet`, a form of the device's
  rows, its SD card and its pairings.
  `DeviceSettings.swift` picks and names those rows and says which buttons the sheet's bar shows; the
  core holds what is staged. `DeviceOpening` is what a fixture starts the tab with open. `Scan/` holds the Scan
  tab: `ScanAction` names each stage's
  buttons and the intent each sends, and the cards draw the binding's `ScanModel`. `Theme/` holds
  the look: the color, type and spacing tokens, the styles that put them on SwiftUI's own elements
  (the ground, glass cards, chips, the prompt line, the counts, the buttons) and the scanline
  shader. Only its `TonedText.swift` imports the binding. `Charts/` holds the channel bars:
  `ChannelBand` splits the binding's bars into runs, and `ChannelsCard` draws them as glowing bars
  or as 3D boxes, by a switch the card carries. `Gallery/`, in debug builds alone, holds a screen
  for each `Fixture`, opened by the launch argument `-WartuiFixture NAME`: the theme's gallery, and
  over a fake core the tabs, the connected device with a node, its satellites or its settings open,
  each stage of a capture and an excluded list that could not be read.
  `tools/ios/previews.sh` draws each as a PNG on three simulators. `Config/Wartui.xcconfig` holds
  the project's build settings, for every target and both configurations: iOS 27, Swift 6, and
  every warning an error. It includes `Signing.xcconfig`, which names no team and reads a
  developer's own from `Local.xcconfig`, a file git ignores, and `Build.xcconfig`, which
  `tools/ios/build-info.sh` writes: the workspace's version, the commit and the release tag.
  `build.sh ios` runs that script, and `Config/Info.plist` carries the commit and the tag into the
  app. Xcode reads the settings before a build starts, so a build started in Xcode alone names the
  commit the script last ran at.
- **`assets/DeadBearRacing`** — Dead Bear Racing's brand files, the bear logo and the wordmark
  font, outside the MIT license (`NOTICE.md`). The app's `BrandResources` task copies the ones it
  uses into its generated resources byte for byte, so `android/` keeps no copy.

## Firmware

- **`firmware/p4-bridge`** — the bridge, on the P4 of a Waveshare ESP32-P4-WIFI6: COBS framing over
  a DMA UART to the host, through the board's CH343, the node bus's two SPI controllers, and a FIFO
  UART with RTS/CTS to its C6. It plans the fleet, so a board scans with no host attached: it
  reads heartbeats, decides what every node scans and sends every `Assign` and `Stop`
  (`src/fleet.rs`). The planner itself is `wartui_proto::fleet`, because a fix in firmware costs
  a reflash and a fix there is tested with `cargo test --workspace` first. It forwards every node
  record to the host, heartbeats included. It reads heartbeats, the answers to its requests to
  calibrate, and sighting batches while a phone is linked, and no other kind. Its image carries the C6's, and
  updates it. It caches a node image in PSRAM for `wartui update-nodes`, and builds
  `UpdateChunk`s from it, a layout in the bus's frozen core (`src/cache.rs`). On a carrier it
  powers the nodes one after another, and restarts them all after a lost or dipped node supply
  (`src/carrier.rs`), and drives the lid fan (`src/fan.rs`). It has each node calibrate its receiver
  after every boot, one node at a time (`src/calibrate.rs`, over `wartui_proto::calibrate`). It keeps the fan's duty, the channel pool, the `wardrive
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
  and owns the channel (`firmware/node/README.md` § "What it does differently"). Keeps the radio
  from acknowledging frames in hardware too, and turns it off when it cannot be sure (`silence`).
  Calibrates the receiver again when the P4 or the host asks, which cures most nodes that start deaf
  (`calibrate`).
  Hops from one assigned channel to the next, reporting each dwell over the node bus, and idles
  servicing the bus when it holds no assignment: from boot, and after a `Stop`. The P4 sends both.
  The node given the Bluetooth scan sniffs nothing and runs one scan after another, back to back.
  Same rule as the bridge: the logic lives in `wartui-proto`, and this crate is the conversation
  with the radio and the bus. Its diagnostics go out of its USB port through `esp-hal`'s own driver
  (`console`).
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
