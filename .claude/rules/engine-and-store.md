---
paths:
  - "crates/wartui-core/**"
  - "crates/wartui-app/src/session.rs"
  - "crates/wartui-app/src/position.rs"
  - "crates/wartui-app/src/watch.rs"
  - "crates/wartui-bridge/src/gate.rs"
  - "crates/wartui-proto/src/fleet.rs"
  - "crates/wartui-proto/tests/integration/fleet.rs"
  - "firmware/p4-bridge/src/fleet.rs"
  - "firmware/common/src/gps.rs"
---

# The engine and the store

The shape of `wartui-core`, and the invariants of its engine. Each is enforced in one place and
explained there at length. The claim is here so an edit stops; follow the pointer before changing
the rule.

## The engine/runtime split is load-bearing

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

How a keypress reaches the engine binds every front end, so that rule is in AGENTS.md §
"Invariants that are easy to break".

## Store is the system of record

`store` is SQLite behind one owner thread with batched transactions and a bounded queue that
**drops rather than blocks** (a stalled engine misses everything, the bridge's reports and every
node's heartbeats included). A capture file holds one run: `Store::create` refuses a path that
exists. `export` (WiGLE CSV) is a view over the store, re-runnable against a finished or
still-running capture. Each bridge status is a `bridge_status` row, with a `bridge_queue` row per
queue and a `bridge_bluetooth` row for its Bluetooth host link: owner, bonds, pairing window,
central and the C6's counters, kept over either link. The `bridge_status` row also keeps the
bridge's own health, the P4's die temperature and the C6's die temperature, rail and heap, and the
carrier's node supply as the P4 takes it to be.
`capture.link` is the link the host used, or `none` for a capture with no device,
written once at creation (`store.rs` `//!`). Each sighting names its `source` row, carries a `slot`
only for a node's, and keeps `freq_mhz`, the frequency a Wi-Fi sighting was heard on
(`docs/sources.md` § "In the store"). `SCHEMA` changes shape as freely as the work needs.
Each change bumps `store::SCHEMA_VERSION`, and a capture stamped anything else is refused rather
than migrated.

A node's record is placed by the position resolved fresh as it arrives, and a host source's by the
fixes around when it was heard (`crates/wartui-core/src/engine/history.rs` `//!`). Both come through
`PositionChain`, trying its tiers in the order the caller builds them, which
`wartui_app::position::Sources` decides for every front end: a host GPS pinned with `--gps` → the
bridge's GPS (its bytes fed in by `runtime::drive`; only the receiver's aiding replies reach the
engine) → a phone's location services (standing down while a tier above holds a fix run) → a host
GPS found by `discover` (NMEA on its own thread, standing down while the bridge's receiver is sending
sentences, or on the Pager only while it holds a fix run) → static `--lat`/`--lon` (test only: it
marks the capture as test data, which is never uploaded) → nothing. `wartui run` has no phone tier.
A `FixFeed` tier takes typed fixes from a phone's location services and stores `platform`,
and refuses a fix whose reported accuracy is missing or worse than 100 m: that keeps cell-tower
fixes out and takes Wi-Fi-assisted ones, since a sighting left unplaced is lost to the game.
`runtime::drive` calls `PositionChain::stand_down`, which applies each tier's stand-down rule.
Which tier answered is stored per row.

## The territory database is a cache

`territory` keeps WDGWars' territories in `territories.db`, at a path the caller gives. It is a
cache of the site's answer, not a capture: it shares nothing with the store, and nothing in it is
the operator's. `territory::SCHEMA_VERSION` names its shape and moves with it.

- The writer reads the file's `application_id` and `user_version` read-only before it writes
  anything. A file with our `application_id` and another `user_version` is deleted and rebuilt
  empty. Any other file is refused, and never written to or deleted, so a capture passed by
  mistake survives. Reading a WAL database's markers can leave an empty `-wal` and a `-shm` beside
  it, as any SQLite reader does.
- The file holds 1° tiles on whole degrees, each with when it was fetched and how many cells it
  holds, a tile with none included. A tile owns the cells whose corner lies in it.
- An import replaces one `Region` of whole tiles in one transaction, its cells and its `tile`
  rows, and leaves everything outside it alone: a reader sees the old region or the new one.
  Gangs are upserted, never deleted by an import.
- `Import::cell` skips a cell the region does not own and returns `false`: the site's answer
  lists the cells that only touch the box's edges.
- `finish` refuses a step that is not positive, a corner of the region off the grid, and a cell
  of the region whose gang is not held, and the old region stays. Tiles outside the region passed
  at their own import. `cell_at` and merging rely on all three. A read refuses a stored step that
  is not positive.
- The file holds one grid. An import on another step deletes every tile outside its region, with
  its cells and the gangs no cell names.
- `trim` keeps the tiles' cells under a cap by removing whole tiles, then the gangs no cell names:
  tiles stamped after its `now` first, then the oldest fetched. It never removes a tile inside a
  region its caller keeps, or one with no cell, so the file exceeds the cap by at most what the
  kept regions hold. Under the cap, or with nothing it may remove, it writes nothing.
- Coordinates are integer micro-degrees, and a cell is named by its south-west corner.
- A cell meets a box when its area meets it: a corner less than a step south or west of the box
  meets it, and so does one on its north or east edge. A line belongs to the cell north and east
  of it.
- A box across the antimeridian is read as two ranges. A merged run never joins two gangs, crosses
  a gap, leaves its row or crosses the antimeridian.
- More cells than the cap is a refusal, never a truncated answer.
- A view's cells and tiles are read in one transaction (`Reader::view_in`), so both come from one
  import.

→ `crates/wartui-core/src/territory.rs` `//!`

## Invariants

- **The engine asks a deaf node to calibrate its receiver again once per run, from inside `handle`,
  and never power-cycles one.** Only the operator does that. The `Recalibrate` goes in the batch of
  the `Listen` that found the node deaf, or at the first tick that nothing holds it back. It goes
  only in a run with `EngineConfig::recover_deaf`, the scan started and the link up, so a watch asks
  no node. Calibrations at the same moment spoil each other, so one request is out at a time, 1 s or
  more after the last and 20 s after any node's join or restart, by when the P4 has asked every node
  that booted. A connect counts as every node's restart. Only an assignable node is asked: an owed
  one that is off the bus or silent keeps its try, and the next goes ahead of it. An answer that it
  calibrated clears the node's tally, one the P4 asked for after a boot included. That one uses up
  no try, and drops a request still owed, since the node is no longer judged deaf. A refusal, a
  failed delivery, 5 s with no answer, a link change or a restart uses the try up, and a restart
  gives no second one: a node deaf after its try stays so and the view says so. The view also names
  a node whose try has been owed for a minute, and the 20 s is never relaxed for it. →
  `crates/wartui-core/src/engine/deaf.rs` `//!`
- **A channel is judged in windows, never over a node's whole life**, so a node that goes deaf
  mid-run is caught and a channel's memory is fixed. One deaf window settles it, or
  `DEAF_WINDOWS_AFTER_HEALTHY` in a row once a window has been healthy since the node's restart or
  calibration. A deaf verdict stands for the rest of that life. A window fills only while the device
  moves, by live positions and the monotonic clock: parked, a healthy node can hear no weak frame.
  Its weakest frame counts either way. A window whose weakest frame is at or above `DEAF_CEILING`
  heard only a near transmitter, and closes with no verdict. →
  `crates/wartui-core/src/engine/deaf.rs` `//!`, `crates/wartui-core/src/engine/motion.rs` `//!`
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
- **One receiver write in flight: none within 50 ms of the last.** The bridge holds one host write
  for its GPS receiver and drops a write that finds it full, so the engine sends no `GpsWrite`
  within `aid::WRITE_GAP` of the last, across batches. A replayed database or a dump's poll waits
  for a later tick or answer; a rate that would break the gap goes at the first tick it clears.
  → `crates/wartui-core/src/engine/aid.rs` `//!`, `firmware/common/src/gps.rs`, `write`
- **A run stops a P4 found scanning before it starts the scan**, and starts only once the P4
  reports stopped, so each capture begins with every node's dedup ring empty: a start that reached
  the P4 first would replace the `Stop`. A run that waits for a GPS fix still stops at once, and
  holds only the start, until a receiver has held a fix for `FIX_WAIT` or the operator presses
  `Enter`. After that the run restarts a P4 found stopped at once, which is how a P4 that resets
  mid-run comes back. A run with no device has no P4 to report: its first tick starts its sources,
  or the wait for a fix. → `crates/wartui-core/src/engine/scan.rs` `//!`, `Startup`
- **A capture that ends itself takes the quit's path, and does so while there is still room.** The
  engine asks once, on the host sample after a write found the disk full, or else on one with less
  than `space::RESERVE` free, and `runtime::run` answers with the function a quit calls: the scan
  is stopped, the last batch committed and `ended_at` written. On a disk already full at the close,
  the last two are lost, so the reserve covers the close, and the writer never waits or retries for
  room. A second way to end a capture would have to repeat each of those steps. A quit or a closed
  link that came first is given no reason. → `crates/wartui-core/src/space.rs` `//!`,
  `crates/wartui-core/src/engine/mod.rs`, `check_space`; `crates/wartui-core/src/runtime.rs` `//!`,
  `quit`
