---
paths:
  - "crates/wartui-pager/**"
  - "crates/wartui-usb/**"
  - "tools/pager/**"
---

# The Pager

The WiFi Pineapple Pager's commands, and the invariants of its Bluetooth adapter and its 6 GHz
source. Each is enforced in one place and explained there at length. The claim is here so an edit
stops; follow the pointer before changing the rule.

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

## Invariants

- **The Pager's Bluetooth adapter is given back on every exit, by a process of its own.** The MIPS
  build aborts on a panic and the firmware ends a payload with `SIGKILL`, so no `Drop` or handler in
  the app can promise it. `wartui-pager --hold-adapter` makes every change and undoes it when its
  standard input ends, which the kernel sees to however the app ends. So nothing else changes
  `blue5` or btusb, nothing but `Held` keeps the pipe's write end, and the helper stays in a process
  group the firmware's signals do not reach. For a Bluetooth capture the helper holds `pineapd`'s
  GPS too, off last and back last, so the app never calls `pineapd::take` for one. A journal it
  locks covers its own death. The change to `blue5` is left uncommitted, but someone else's
  `uci commit` can save it, and a reboot then keeps it. So the give-back reads the setting
  afterward, and corrects a saved one with the only `uci commit` wartui runs: for `blue5` alone, and
  never with anyone else's change pending. Each wait for the helper is the sum of its steps' limits,
  never a number beside them. Only interface `:1.0` is ever written to btusb: unbinding `:1.1` alone
  hangs the Pager's kernel until it reboots.
  → `crates/wartui-pager/src/adapter/mod.rs` `//!`, `Interface`, `restore` and `give_back`;
  `src/adapter/keeper.rs`, `Held`
- **The 6 GHz source changes nothing on the Pager.** It reads `pineapd`'s recon through the daemon's
  socket with GET requests, so no exit has anything to give back. A change to `pineapd`'s bands or
  hop would need the adapter helper's give-back. → `crates/wartui-pager/src/source.rs` `//!`
