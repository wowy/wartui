---
paths:
  - "**/Cargo.toml"
  - "**/Cargo.lock"
  - ".github/dependabot.yml"
  - "crates/wartui-central/src/lib.rs"
---

# Held dependencies

The crates held at a version on purpose. Each is a second copy or a wrong encoder away from a build
that fails or a firmware that panics, so read its bullet before moving it.

- **The C6's `trouble-host`, and the host's in `wartui-central`, is 0.8.0 from the `wowy/trouble`
  fork, pinned by one rev, with one upstream commit, the move to bt-hci 0.11, and takes no other
  change.** The release builds on
  bt-hci 0.10, whose encoder and parameter-request replies are wrong. The C6 and `wartui-central`
  name `bt-hci` themselves, held at the version `trouble-host` resolves, and the fork goes when a
  release builds on 0.11. Move both revs together, and read `wartui-central` against the new one:
  it relies on what this rev does with a lost bond, a full queue and its logs. → `firmware/p4-radio/Cargo.toml` and the
  root `Cargo.toml`, `[patch.crates-io]`; `firmware/p4-radio/README.md` § "Dependency versions";
  `crates/wartui-central/src/lib.rs` `//!`
- **`embassy-sync` is held at 0.8, the version `trouble-host` builds against, in the C6 and in
  `wartui-central`'s tests.** Both hand `trouble-host` a `NoopRawMutex`, and a higher one is a second
  copy whose mutex does not implement the `RawMutex` it takes (E0277). Dependabot ignores its minor
  and major releases; a new `trouble-host` moves it, by hand. The P4 and `firmware/common` name 0.9.
  → `.github/dependabot.yml`; `firmware/p4-radio/README.md` § "Embassy and `embedded-io-async`"
- **Every crate `esp-radio` also depends on is held at the version `esp-radio` resolves.**
  `esp-radio 1.0.0-rc.0` requires `esp-hal ~1.3.0`, which walls off `esp-hal` and `esp-rtos`
  outright. The others — `esp-alloc`, `esp-sync`, `esp-metadata-generated`, `esp-wifi-sys-*` — go
  higher perfectly happily, and a higher one is a *second copy* rather than an upgrade: a duplicate
  `__esp_radio_printf` that fat LTO refuses, or a second `esp-alloc` whose `HEAP` nothing fills,
  which builds and then panics on the first task the radio spawns. The node and the C6 are the firmwares
  that link `esp-radio`; Dependabot ignores them and each firmware's CI job counts the versions; a new `esp-radio` moves all of them at once, by hand.
  The node's `build.rs` also refuses any `esp-wifi-sys-esp32c5` but 0.4.0, until the offsets in
  `firmware/node/src/calibrate.rs` are checked against the new one.
  → `firmware/p4-radio/README.md` § "Dependency versions"
- **`colorgrad` is held at the version `tui-bar-graph` resolves.** `BarGraph::with_gradient` takes
  that copy's `Gradient` trait, so a higher `colorgrad` is a second copy whose gradients do not
  satisfy it, and `chart.rs` stops compiling (E0277). Dependabot ignores its minor and major
  releases; a new `tui-bar-graph` moves both at once, by hand. → `.github/dependabot.yml`
