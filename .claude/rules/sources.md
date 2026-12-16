---
paths:
  - "docs/sources.md"
  - "crates/wartui-core/src/source.rs"
  - "crates/wartui-core/src/source/**"
  - "crates/wartui-core/tests/integration/source.rs"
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
  push stalls the platform's scanner. A sighting older than 5 s at arrival is refused and counted,
  since it is placed where the host is now. → `docs/sources.md` § "The feed"
- **A sighting reaches the store only through the engine**, as `Event::Source`. That is what
  orders it against a stop, drops an excluded SSID before it is recorded, places it and
  deduplicates it. A feed that wrote to the store would skip all four.
  → `docs/sources.md` § "Through the engine"
- **No excluded SSID is recorded from any source.** → `docs/sources.md` § "Through the engine";
  AGENTS.md § "Invariants that are easy to break" for the log's half of the rule
- **Deduplication is per address and source, over 60 s, and a stronger sighting is always kept.**
  Two sources never deduplicate each other. → `docs/sources.md` § "Deduplication"
- **A host source writes no `slot` and no `raw_body`.** `slot` names a node, and `raw_body` is a
  node record that wartui's decoder can read again. → `docs/sources.md` § "In the store"
- **A band is read from `freq_mhz`, never from a channel number alone.** A 6 GHz channel number
  is also a 2.4 or 5 GHz one. → `docs/sources.md` § "In the store"
- **A new kind of sighting gets a table and a feed variant of its own**, never columns on
  `observation` and never a `RecordKind` value, which is the node bus's.
  → `docs/sources.md` § "Kinds of sighting"
- **A capture takes Bluetooth from one place.** A host Bluetooth source turns the fleet's off.
  → `docs/sources.md` § "Bluetooth"
