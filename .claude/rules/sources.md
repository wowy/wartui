---
paths:
  - "docs/sources.md"
  - "crates/wartui-core/src/source.rs"
  - "crates/wartui-core/src/source/**"
  - "crates/wartui-core/tests/integration/source.rs"
  - "crates/wartui-core/src/engine/**"
  - "crates/wartui-core/src/runtime.rs"
  - "crates/wartui-core/src/store.rs"
  - "crates/wartui-core/src/store/**"
  - "crates/wartui-core/src/record.rs"
  - "crates/wartui-core/src/export.rs"
  - "crates/wartui-bridge/src/sim/**"
  - "crates/wartui-ffi/src/feeds.rs"
  - "crates/wartui-mobile/src/source.rs"
  - "crates/wartui-pager/src/source.rs"
  - "crates/wartui-pager/src/source/**"
  - "android/app/src/main/kotlin/racing/deadbear/wartui/source/**"
---

# Sighting sources

The invariants of the receivers a capture takes sightings from beside its nodes. Each is explained
at length in `docs/sources.md`. The claim is here so an edit stops; follow the pointer before
changing the rule.

- **A source is a host-side feed, never a wire change.** No message on the node bus or the host
  link exists for one, and no firmware version moves. → `docs/sources.md` § "What a source is"
- **A capture has a device for its whole run, or none, and never falls back to none.** The session's
  link settles it: with no link the capture records `none` and runs on its host sources, and with
  one that does not answer it waits and shows the fault. A fallback would hide a loose cable. The
  engine sends nothing in a run with no device, which one check at the end of `handle` holds. A
  start with no device and no source for the scan type is refused before the store exists.
  → `docs/sources.md` § "A capture with no device"; `crates/wartui-app/src/session.rs` `//!`,
  `missing_source`; `crates/wartui-core/src/engine/mod.rs` `//!`
- **A source never blocks on the feed.** A full feed drops the sighting and counts it: a blocked
  push stalls the platform's scanner. A sighting older than 30 s when the engine takes it is
  refused and counted, whatever source heard it. The wait in the feed counts.
  → `docs/sources.md` § "The feed"
- **A host source's sighting is placed where the host was when it was heard, and `rx_at` is that
  time**, so a row's time and position are of one moment. The position is between the fixes on each
  side, kept by the monotonic clock, never by the wall clock, which steps mid-capture, or a
  receiver's satellite time. It is never further than the chain's age limit from a fix. One with no
  fix near is recorded unplaced. So rows are not in `rx_at` order by `id`, and a reader that walks
  them by `id` allows for a host source's row up to 30 s late.
  → `crates/wartui-core/src/engine/history.rs` `//!`; `docs/sources.md` § "Through the engine"
- **A sighting reaches the store only through the engine**, as `Event::Source`. That is what
  orders it against a stop, drops an excluded SSID before it is recorded, places it and
  deduplicates it. A feed that wrote to the store would skip all four.
  → `docs/sources.md` § "Through the engine"
- **No excluded SSID is recorded from any source.** A cell's operator name is not one, and is never
  matched. → `docs/sources.md` § "Through the engine";
  AGENTS.md § "Invariants that are easy to break" for the log's half of the rule
- **Host deduplication is the node's rule, per source**: 1,024 addresses, or cells by their whole
  identity, an entry that expires 60 s after its address or cell was last recorded, a sighting
  stronger by its kind's margin recorded at once, and the oldest-inserted entry evicted. It also
  records a placed sighting when none in the window was, and one carrying a name or identifier none
  had, which the export relies on. Two sources never deduplicate each other. → `docs/sources.md` §
  "Deduplication", `crates/wartui-proto/src/dedup.rs` `//!`
- **A host source writes no `slot` and no `raw_body`.** `slot` names a node, and `raw_body` is a
  node record that wartui's decoder can read again. → `docs/sources.md` § "In the store"
- **A cell is kept only with its full identity, and no log holds one.** `CellId::new` is the one
  check, for every adapter. The `Debug` of a cell's identity and of its operator's name leaves them
  out, and no field on a type that holds one is logged another way.
  → `crates/wartui-core/src/cell.rs` `//!`
- **Every sighting's id comes from one counter the writer thread owns**, whichever table it goes in,
  since an upload splits at ids. SQLite's own numbering would give each table its own.
  → `crates/wartui-core/src/store/writer.rs` `//!`
- **A band is read from `freq_mhz`, never from a channel number alone.** A 6 GHz channel number
  is also a 2.4 or 5 GHz one. A NULL frequency is no known band. That binds the export's columns and bands and the engine's
  per-channel count and band estimates. → `docs/sources.md` § "In the store"
- **A new kind of sighting gets a table and a feed variant of its own**, never columns on
  `observation` and never a `RecordKind` value, which is the node bus's.
  → `docs/sources.md` § "Kinds of sighting"
- **A host source stores the node's `AuthMode` tokens**, never a platform's own security string:
  the export quotes the stored text. → `docs/sources.md` § "Kinds of sighting"
- **A capture takes Bluetooth from one place, for the whole run.** Its configuration names it: the
  fleet, or the host source the operator chose. With a source, the engine asks the fleet for Wi-Fi
  alone at every start, restart and reconnect, whatever state the source reports. There is no
  fallback to the nodes: a source's problem shows as its state, and a node taking over would hide
  it.
  → `docs/sources.md` § "Bluetooth"
