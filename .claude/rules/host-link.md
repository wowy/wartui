---
paths:
  - "crates/wartui-bridge/**"
  - "crates/wartui-usb/**"
  - "crates/wartui-desktop/src/serial.rs"
  - "crates/wartui-desktop/src/discover.rs"
  - "crates/wartui-proto/src/link/**"
  - "crates/wartui-proto/src/host_owner.rs"
  - "crates/wartui-proto/src/host_queue.rs"
  - "firmware/p4-bridge/src/host.rs"
  - "firmware/p4-bridge/src/host_rx.rs"
  - "firmware/p4-bridge/src/link.rs"
  - "firmware/p4-bridge/src/main.rs"
  - "firmware/p4-bridge/src/ble.rs"
  - "crates/wartui-app/src/ops/**"
  - "crates/wartui-app/src/view/**"
  - "crates/wartui/src/*.rs"
  - "crates/wartui/src/flash/**"
  - "crates/wartui-desktop/src/gps.rs"
  - "crates/wartui-pager/src/capture.rs"
---

# The host link

The invariants of finding a device, opening a link to it and holding the P4's host queue. Each is
enforced in one place and explained there at length. The claim is here so an edit stops; follow the
pointer before changing the rule.

- **Finding the bridge means transmitting into what is opened**, so the sweep opens CH343s and
  nothing else, which means finding a bridge never writes to a node, and `wartui reset` — which
  transmits before anything has identified itself — never sweeps at all. A CH343 reports a serial
  number of its own, so the bridge's address is learned only by asking: any CH343 gets
  `Identify` every 500 ms for up to 3 s (`serial::probe`), for `wartui ports`, `update-device`,
  `update-nodes` and an address `--device` names, and the CH343's serial number is remembered
  beside the address so a run opens that port first. `update-device` and `update-nodes` ask every
  CH343 when an operator at a terminal names no device, to list those that answer. Under `--yes` or
  with no terminal they ask the remembered port first, and the others only when it does not settle
  which board it is; a `--device` path is the only port asked (`crates/wartui/src/pick.rs` `//!`).
  The GPS search is the other side: it opens everything but the fleet's boards (any CH343 and any
  Espressif vendor ID), writes to none of them while searching, and only the rate configuration to
  the port it settles on. The Pager holds it to its USB-A port by USB
  location (`GpsConfig::behind`), since the serial chip inside the Pager passes for a receiver.
  `discover_ports` lists those boards for `flash-nodes`, `update-device`, boot watching and
  `wartui ports`, and `discover_bridges` is what the sweep, the probe and `reset` read.
  → `crates/wartui-bridge/src/ports.rs` `//!`, `serial::probe` /
  `serial::select` / `serial::unambiguous_bridge`, `crates/wartui-desktop/src/discover.rs` `//!`,
  `crates/wartui-desktop/src/gps.rs` `//!`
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
- **A bridge on another major, or another build of this one, is incompatible: the host shares the
  frozen core with it and nothing else.** Its `Ready`'s rest goes unread, and it is reported as
  `LinkEvent::Incompatible`, never as a connection. Toward it the host reads `Ready` and `Update`,
  sends `Identify`, `Reset` and `Update`, starts no capture and updates it; every other command
  refuses it with one wording, and `update-device` and a phone's `updateBridge` are the fix. A
  bridge a minor apart is compatible and a note. The send rule is enforced once, in `LinkHandle`'s
  sends, from a flag the transport sets from each `Ready`, since over USB a bridge turns
  compatible under a held connection. → `crates/wartui-bridge/src/lib.rs` `//!`, `src/gate.rs`
  `//!`; `crates/wartui-app/src/view/faults.rs` `//!`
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
