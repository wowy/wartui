---
paths:
  - "docs/sources.md"
  - "crates/wartui-core/src/source.rs"
  - "crates/wartui-core/src/source/**"
  - "crates/wartui-core/tests/integration/source.rs"
  - "crates/wartui-core/src/engine/**"
  - "crates/wartui-core/src/runtime.rs"
  - "crates/wartui-core/src/store.rs"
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
- **A source never blocks on the feed.** A full feed drops the sighting and counts it: a blocked
  push stalls the platform's scanner. A sighting older than the feed's limit at arrival, 5 s unless
  a bench widened it, is refused and counted, since it is placed where the host is now. `rx_at` is
  its arrival, never the time it was heard. → `docs/sources.md` § "The feed"
- **A sighting reaches the store only through the engine**, as `Event::Source`. That is what
  orders it against a stop, drops an excluded SSID before it is recorded, places it and
  deduplicates it. A feed that wrote to the store would skip all four.
  → `docs/sources.md` § "Through the engine"
- **No excluded SSID is recorded from any source.** → `docs/sources.md` § "Through the engine";
  AGENTS.md § "Invariants that are easy to break" for the log's half of the rule
- **Deduplication is per address and source, over 60 s, and keeps any sighting the export would
  pick over those the window has kept**: placed over unplaced, then stronger. Two sources never
  deduplicate each other. → `docs/sources.md` § "Deduplication"
- **A host source writes no `slot` and no `raw_body`.** `slot` names a node, and `raw_body` is a
  node record that wartui's decoder can read again. → `docs/sources.md` § "In the store"
- **A band is read from `freq_mhz`, never from a channel number alone.** A 6 GHz channel number
  is also a 2.4 or 5 GHz one. That binds the export's columns and bands and the engine's
  per-channel count. → `docs/sources.md` § "In the store"
- **A new kind of sighting gets a table and a feed variant of its own**, never columns on
  `observation` and never a `RecordKind` value, which is the node bus's.
  → `docs/sources.md` § "Kinds of sighting"
- **A host source stores the node's `AuthMode` tokens**, never a platform's own security string:
  the export quotes the stored text. → `docs/sources.md` § "Kinds of sighting"
- **A capture takes Bluetooth from one place.** The engine's configuration holds the choice, so a
  reconnect or a settings save cannot turn the fleet's back on, and the fleet gives Bluetooth up
  only to a source that is running.
  → `docs/sources.md` § "Bluetooth"
