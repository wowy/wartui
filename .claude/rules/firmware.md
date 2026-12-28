---
paths:
  - "firmware/**"
  - "crates/wartui-proto/**"
---

# Firmware

Each firmware's checks, and the invariants of the P4 and of a node's radio. Each is enforced in one
place and explained there at length. The claim is here so an edit stops; follow the pointer before
changing the rule.

## Commands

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

## Invariants

- **Every reset goes through `reboot()`.** On a C5, a bare `software_reset()` before
  `esp_hal::init` has cleared `reset_event_bypass` does not reboot the board, it stops it.
  `esp-hal`'s C5 `pre_init` clears it; both firmwares share the one funnel so every reset takes
  the benched path. → `firmware/common/src/lib.rs`, `reboot`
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
- **The node passes `CA` with 802.11d off for the regulatory domain, and that is not a
  preference**: `esp-radio` defaults to world safe mode with 802.11d on, and the driver refuses
  every channel outside the country's entry in ESP-IDF's table. `CA` lists 2.4 GHz 1–13, where
  `US` stops at 11, and 802.11d off keeps a beacon's country from replacing it.
  → `firmware/node/src/main.rs`, `firmware/node/README.md`
- **Setting a node's channel is not `set_channel` alone** — without promiscuous mode on across the
  change it does not stick, and a node whose channel silently did not change reads as a dead node
  rather than a bug. → `firmware/node/src/radio.rs`, `park`
- **A node never transmits Wi-Fi, and scans nothing if it cannot prove that.** A MAC with an address
  to match acknowledges frames in hardware, so the node runs Wi-Fi in `WIFI_MODE_NULL` with address
  matching off, and reads the match bits back before every dwell and every Bluetooth scan. If it
  cannot reach that state, cannot cap its transmit power or finds a bit set, it turns its radio off
  until it restarts, stays on the bus and says so in its heartbeats. Once off, nothing may touch
  the radio or the PHY: no `radio::*`, no scan, no `silence::holds`, no rail or die read. → `firmware/node/src/silence.rs` `//!`,
  `docs/node-silence-findings.md`
- **The P4 has each node calibrate its receiver again after every boot, one node at a time, and a
  node never does it by itself.** The nodes are powered 100 ms apart, close enough for their
  starting radios to spoil each other's calibration. That can leave one deaf to weak frames, and a
  second calibration cures most of them. Two at the same moment spoil each other, and only the P4
  can keep them apart, so do not move the start onto a node's own clock or a shared moment such as
  an assignment or the end of an update. The sequence waits for the last boot, leaves 500 ms after
  each answer, a host's `Recalibrate` included, and retries. It runs with no host.
  → `crates/wartui-proto/src/calibrate.rs` `//!`, `firmware/p4-bridge/src/calibrate.rs` `//!`,
  `docs/deaf-calibration-findings.md`
- **A node calibrates between dwells or Bluetooth scans, never with the radio off**, and skips the
  library's I/Q step, which starts a transmit tone. A request that comes during an update or with the
  radio off is refused at once, never kept. Its offsets into the PHY library hold for
  `esp-wifi-sys-esp32c5` 0.4.0 alone, and `build.rs` refuses any other.
  → `firmware/node/src/calibrate.rs` `//!`
- **Node ports that are off rise one a write, 100 ms apart, never together**, at a boot and in every
  restart, on every board. Several nodes that start in the same instant brown out and reset, on a
  steady supply too, and so does one bus started after the other. Do not join the writes to save the
  1.3 s. The gap does not space the calibrations, which the P4 keeps apart afterwards. A supply taken
  as out is waited for with every port high, never by switching ports, so nodes that return with it
  start together and some may brown out once.
  → `firmware/p4-bridge/src/carrier.rs` `//!`, `crates/wartui-proto/src/carrier.rs` `power_up`,
  `docs/deaf-calibration-findings.md`
- **A node turns off Wi-Fi's disconnected-station power management**, because the radio Bluetooth
  shares sleeps with it on, and a Bluetooth scan then succeeds at every command and hears nothing.
  Only a station starts it, and `WifiController::new` starts one before the node leaves station
  mode.
  → `firmware/node/src/main.rs`, `firmware/node/src/ble.rs` `//!`, `docs/bluetooth-scan-findings.md`
- **A node's promiscuous callback runs in the Wi-Fi task, on a buffer that dies when it returns.**
  It cannot capture state and must not block. → `firmware/node/src/sniff.rs` `//!`
