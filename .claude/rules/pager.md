---
paths:
  - "crates/wartui-pager/**"
  - "crates/wartui-usb/**"
  - "tools/pager/**"
---

# The Pager

The WiFi Pineapple Pager's commands, and the invariants of what a capture borrows from it and of
its own sources. Each is enforced in one place and explained there at length. The claim is here so
an edit stops; follow the pointer before changing the rule.

## Commands

See the Pager's screens without a Pager, a PNG each, drawn from the test fixtures:

```sh
cargo run -p wartui-pager --example render -- OUT_DIR
```

Build the Pager's payload, `dist/wartui-pager-payload-<version>.tar.gz`
(`crates/wartui-pager/README.md` § "Installing"):

```sh
cargo +nightly zigbuild --release -Z build-std=std,panic_abort \
  --target mipsel-unknown-linux-musl -p wartui-pager
tools/pager/package.sh target/mipsel-unknown-linux-musl/release/wartui-pager dist
```

Packaging writes the Rust crates' license notices into the payload's `licenses.txt`, so it needs
cargo-about 0.9.3 (`cargo install --locked --features cli cargo-about@0.9.3`).

## Invariants

- **What a capture, a pairing or Map on Home borrows from the Pager is given back on every exit, by
  a process of its own.** The MIPS build aborts on a panic and the firmware ends a payload with
  `SIGKILL`, so no `Drop` or handler in the app can promise it. `wartui-pager --hold-adapter` makes
  every change and undoes it when its standard input ends, which the kernel sees to however the app
  ends. So nothing else changes `blue5`, btusb or `pineapd`'s config, nothing but `Held` keeps the
  pipe's write end, and the helper stays in a process group the firmware's signals do not reach.
  Every capture but the simulator's goes through it, USB ones and those with no device included, and
  Map on Home too:
  `pineapd`'s GPS, its bands in prefer 6 GHz, and over Bluetooth the adapter, `pineapd` changed last
  and given back last. A journal it locks covers its
  own death, and a new helper gives back what one left before it takes. The changes to `blue5` and
  `pineapd` are left uncommitted, but someone else's `uci commit` can save them, and a reboot then
  keeps them. So the give-back reads each setting afterward, and corrects a saved one with the only
  `uci commit`s wartui runs: for `blue5` alone, and for `pineapd` with only its own bands and GPS
  pending, never with anyone else's change. The GPS's change is its own only when the capture made
  it and set it back. A value that someone else's pending change keeps from that commit, `blue5`'s
  or the bands', is set back, pending, and reported, and drops out of the journal: no later helper
  could commit it either, and a record kept would refuse every capture. Each wait for the helper is the sum of its steps'
  limits, never a number beside them. Only interface `:1.0` is ever written to btusb: unbinding
  `:1.1` alone hangs the Pager's kernel until it reboots.
  → `crates/wartui-pager/src/adapter/mod.rs` `//!`, `Interface`, `restore` and `give_back`;
  `src/adapter/keeper.rs`, `Held`; `src/pineapd.rs` `//!`, `restore`
- **Prefer 6 GHz narrows one interface, and the helper does it.** Only the enabled, hopping
  interface whose radio lists 6 GHz has its `bands` set to `6`, in the same `pineapd` restart as the
  GPS. `wlan0mon` keeps its bands, and its 2.4 GHz is recorded. The Wi-Fi source takes every band in
  both modes. It only reads, `pineapd`'s recon with `GET` requests on the daemon's socket and each
  radio's channels with `iw`, so in all channels the Pager is unchanged. `iw` is what tells
  `wlan0mon`, whose `bands` lists `6` on a radio without it, from a radio that hears 6 GHz, for the
  `6 GHz off` an operator sees in either mode.
  → `crates/wartui-pager/src/pineapd.rs`, `survey`; `src/source.rs` `//!`
- **The Bluetooth source borrows nothing of its own, and is off by default.** Over USB and with no
  device it only sends `GET`s to the daemon that serves `blue5`'s results, and never touches
  `blue5`, btusb or uci. Over Bluetooth it listens on the adapter the capture borrowed, so every
  stop drops it before the adapter goes back. → `crates/wartui-pager/src/source/bluetooth.rs` `//!`,
  `src/source/blue5.rs` `//!`
- **A capture with no device is Home's Link on None, and nothing else.** A device that does not
  answer is waited for. `capture::Over` names the simulator, a link and no device apart, since the
  first and the last both have no link to save: a real capture read as the simulator's is marked as
  test data and never uploaded. The choice is `[pager] device`, never a value of `[device] link`,
  which `wartui run` reads. → `crates/wartui-pager/src/capture.rs` `//!`, `Over`; `src/main.rs`,
  `asked`
- **Listening beside the link never costs the link a connect.** The controller refuses a connect
  while it scans, so the listener's scan is seen to its end before the next one, a start or a stop
  is never dropped halfway, and what is called with each advertisement never waits.
  → `crates/wartui-central/src/scan.rs` `//!`, `src/lib.rs` § "Listening beside the link"
