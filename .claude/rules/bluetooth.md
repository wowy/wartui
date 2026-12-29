---
paths:
  - "firmware/p4-radio/**"
  - "crates/wartui-central/**"
  - "firmware/p4-bridge/src/ble.rs"
  - "firmware/p4-bridge/src/bonds.rs"
  - "firmware/p4-bridge/src/wardrive_esp.rs"
  - "firmware/p4-bridge/src/link.rs"
  - "firmware/p4-bridge/src/radio.rs"
  - "firmware/p4-bridge/src/main.rs"
  - "firmware/common/src/last_panic.rs"
  - "crates/wartui-bridge/src/lib.rs"
  - "crates/wartui-bridge/src/ble.rs"
  - "crates/wartui-bridge/src/ble/**"
  - "crates/wartui-bridge/src/pairer.rs"
  - "crates/wartui-bridge/src/pipe/inbox.rs"
  - "crates/wartui-proto/src/ble.rs"
  - "crates/wartui-proto/src/bonds.rs"
  - "crates/wartui-proto/src/host_owner.rs"
  - "crates/wartui-proto/src/radio_link/**"
  - "crates/wartui-proto/src/wardrive_esp/**"
  - "crates/wartui-desktop/src/bluez.rs"
  - "crates/wartui-desktop/src/radio.rs"
  - "crates/wartui-desktop/src/radio/**"
  - "crates/wartui-pager/src/adapter/**"
  - "crates/wartui-pager/src/pairing.rs"
  - "crates/wartui-pager/src/capture.rs"
  - "crates/wartui/src/main.rs"
  - "crates/wartui/src/bluetooth.rs"
  - "crates/wartui-app/src/ops/pair.rs"
  - "crates/wartui-ffi/src/radio.rs"
  - "crates/wartui-mobile/src/link.rs"
  - "android/app/src/main/kotlin/racing/deadbear/wartui/gatt/**"
  - "docs/wardrive-esp.md"
---

# Bluetooth

The invariants of the C6, its bonds, the Bluetooth host link and the WardriveESP service. Each is
enforced in one place and explained there at length. The claim is here so an edit stops; follow the
pointer before changing the rule.

- **One wire is not ours: the WardriveESP service.** The C6 offers it to a phone while
  `wardrive esp` is on. It carries text lines in the vendored protocol's frames, written from
  `docs/vendor/wardrive-esp/PROTOCOL.md`, and shares no path with host frames or the node bus: a
  phone's command arrives as its own radio-link record and never reaches the host frame decoder.
  → `crates/wartui-proto/src/wardrive_esp/mod.rs` `//!`, `docs/wardrive-esp.md`
- **No Bluetooth bond's key reaches a log, at any level.** It lets whoever reads the log decrypt
  the link and pass for this host. TrouBLE's `BondInformation`, `LongTermKey`,
  `IdentityResolvingKey` and whatever holds one, an `Identity` or a `ConnectionEvent`, print it in
  `Debug`. So `wartui-central` holds bonds in a type that does not, and enables the `log` feature of
  neither `trouble-host`, which logs identity keys at the pinned rev, nor `bt-hci`, which handles the
  command that carries the long term key. → `crates/wartui-central/src/bonds.rs`, `Bond`;
  `crates/wartui-central/Cargo.toml`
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
- **Every Bluetooth adapter, the desktop's, the phone's and the Pager's, holds Up's notifications in
  a fixed queue, and a full queue ends the link.** The driver reads none while a write waits for
  its answer or the engine's queue is full. Up is a byte stream, so a loss cuts a frame: never
  drop a notification to make room, and never let the queue grow without bound. On the desktop a
  task reads btleplug's notifications into it, since on macOS btleplug holds 256, under half a second
  of a full link, and drops the oldest past that, telling only the log: never read those streams
  from the driver.
  → `crates/wartui-bridge/src/pipe/inbox.rs` `//!`, `crates/wartui-desktop/src/radio/incoming.rs`
  `//!`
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
