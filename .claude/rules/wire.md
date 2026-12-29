---
paths:
  - "crates/wartui-proto/**"
  - "firmware/**"
  - "crates/wartui-bridge/src/wire.rs"
  - "crates/wartui-core/src/engine/rx.rs"
  - "docs/node-bus.md"
---

# The wire

The invariants of the node bus, the wire formats and their frozen cores. Each is enforced in one
place and explained there at length. The claim is here so an edit stops; follow the pointer before
changing the rule.

- **The wire is ours, in both directions, and shares nothing with the vendor's.** Every node-bus
  transfer is a fixed 1,044 bytes with a magic, `bus::BUS_VERSION` and a CRC, carrying records of a
  type byte, a length and a body. The type byte is the message, numbered per direction: up,
  `Heartbeat` (63 bytes, its prefix and the node's MAC first), `Sightings` (3 plus records of 12
  plus the SSID and the trailer, up to 1024), `UpdateStatus` (6), `Panic` (the MAC and up to 240
  bytes of the last boot's panic text, 6 to 246), `Listen` (7 plus 12 per channel dwelt on since the
  last, 19 to 499) and `Recalibrated` (9); down, `Assign` (8), `Stop` (empty), and `UpdateBegin`
  (41), `UpdateChunk` (6 to 1029), `UpdateCommit` (1), `UpdateAbort` (1), `UpdateConfirm` (empty)
  and `Recalibrate` (empty). The P4 checks the framing and passes every node record to the host as
  `FromNode`, heartbeats included, and every host `ToNode` to its node. It reads heartbeats for its
  planner, authors every `Assign` and `Stop`, authors a `Recalibrate` after each boot of a node and
  reads the `Recalibrated`, and builds the `UpdateChunk`s from its node image cache; the host sends
  a node only an update's other records and `Recalibrate`. Encode/decode is written out by hand,
  never by transmuting a packed struct, and pinned byte-for-byte in
  `crates/wartui-proto/tests/integration/bus.rs` and `tests/integration/wire.rs`. Link frames are up
  to 1152 bytes each way. `docs/node-bus.md` has the table.
- **A wire change means updating every node at once.** `wartui-proto` is a path dependency of every
  firmware. A record whose body is not its type's length is counted as `incompatible` and named in
  the footer (`N frames from an older firmware — update`), never admitted to the node table and
  never half-decoded. A heartbeat whose prefix names another major or minor is the exception: its
  node is shown as `needs update` (older) or `newer firmware` (newer), and the P4 leaves it out of
  its plan and sends it nothing. Once its heartbeat has named that version, its sighting batches are
  counted `incompatible` and not recorded. The P4 decodes heartbeats, sighting batches and
  `Recalibrated`, and encodes `Assign`, `Stop` and `Recalibrate`, so a change to those six layouts
  costs a P4 reflash too (`wartui update-device`, from the same tree); any other node message passes
  through it unread and does not. `wartui update-nodes` updates the nodes over the bus.
- **The sighting trailer means what the kind says it means, and the wire layer never interprets
  it.** For Wi-Fi it is the roaming consortium element's body verbatim; for BLE it is a flags
  byte (random address, connectable), then two bytes of company identifier when the advertiser
  sent one. The split is made once, in the engine's
  sightings path, per record; keeping `bus` byte-transparent over the trailer is what lets a change
  to how an identifier is *read* cost a re-export rather than a reflash.
  → `crates/wartui-proto/src/bus/sighting.rs`, `SightingMsg::ext`;
  `crates/wartui-proto/src/beacon.rs`, `rcoi_text`; `crates/wartui-proto/src/hci.rs`,
  `BleTrailer`; `crates/wartui-core/src/engine/rx.rs`
- **A record-carrying transfer is acknowledged, an idle one never**, so an idle transfer cannot
  acknowledge lost data. Toward the P4 each slot is stop-and-wait. Toward a node the P4 keeps two
  numbered flights out and the node takes them strictly in order, dropping any flight past one it
  missed, and any but a `SYNC` flight until it has taken one since boot. So delivery toward a node
  stays in order: the host's update session counts on it. Every message is safe to take twice.
  → `crates/wartui-proto/src/bus/mod.rs` `//!`, `crates/wartui-proto/src/bus/window.rs`
- **The radio link's core is frozen around the UART, even before 1.0**, so any P4 build can
  identify and update any C6 build and a link change never costs a wired flash.
  → `crates/wartui-proto/src/radio_link/mod.rs` `//!`
- **The node bus's core is frozen, even before 1.0**, so any host and P4 can identify and update
  any node build, and a node never needs a wired flash.
  → `crates/wartui-proto/src/bus/mod.rs` `//!`
- **The host link's core is frozen, even before 1.0**, so any later host can reach, identify,
  update and restart any bridge that carries it. `link::FRAME_VERSION` is 2 and never moves.
  → `crates/wartui-proto/src/link/mod.rs` `//!`
