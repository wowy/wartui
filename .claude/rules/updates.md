---
paths:
  - "crates/wartui-proto/src/ota.rs"
  - "crates/wartui-proto/src/ota/**"
  - "firmware/common/src/ota.rs"
  - "firmware/node/src/ota.rs"
  - "firmware/p4-bridge/src/update.rs"
  - "firmware/p4-bridge/src/cache.rs"
  - "crates/wartui-core/src/ota.rs"
  - "crates/wartui-app/src/update/**"
  - "crates/wartui/src/flash/**"
  - ".github/workflows/release.yml"
  - "crates/wartui/src/main.rs"
  - "crates/wartui/src/ota.rs"
  - "crates/wartui-bridge/src/pace.rs"
  - "crates/wartui-core/src/runtime.rs"
  - "crates/wartui-core/src/runtime/**"
  - "crates/wartui-mobile/src/update.rs"
  - "firmware/node/src/main.rs"
  - "firmware/p4-radio/src/**"
  - "firmware/p4-bridge/src/host.rs"
  - "firmware/p4-bridge/src/main.rs"
---

# Updates

The invariants of an image on trial and of the commands that send one. Each is enforced in one place
and explained there at length. The claim is here so an edit stops; follow the pointer before
changing the rule.

- **An updated node image is confirmed only by hearing the bridge.** The first record from the P4 a
  trial image decodes — assign, stop, update confirm or an update record — marks it valid; nothing
  else does, because hearing the bridge is the whole test. A stopped P4 sends an idle node
  nothing, so on a stopped fleet `wartui update-nodes`'s `UpdateConfirm` or the next scan's
  `Assign` is what confirms a trial image. Rollback is the node app's
  job, since the prebuilt espflash bootloader has none and reads no image state: the third
  unconfirmed boot returns `otadata` to the other slot. The `trial` flash sector, not `otadata`,
  records which slot is on trial and how many times it has booted, one cleared bit per boot,
  because power cycles are routine on these nodes and RTC memory does not survive them. With no
  watchdog, those power cycles are also what rolls back a hung image. Every step's flash writes
  are ordered so a power cut cannot leave an image running untrialed. The P4 bridge's C6 shares
  the trial: its image is confirmed once it has heard the P4's hello and its Bluetooth host has
  started advertising, one that has not advertised 30 s after boot restarts itself, and that
  restart and the P4's resets count its boots. So does the P4: the first host frame it decodes confirms its image, which a phone's command is not, and a trial boot arms its RTC watchdog,
  whose resets count its boots, so a hung P4 image or one no host hears rolls back after three.
  → `firmware/common/src/ota.rs` `//!`, `crates/wartui-proto/src/ota/trial.rs` (the sector's fixed
  layout), `firmware/node/README.md` § "Over-the-air updates", `firmware/p4-bridge/src/update.rs`
- **Updates follow the link, and a failed one over Bluetooth is recovered over USB.**
  `update-device` and `update-nodes` pick theirs as every command does (`link_for`); the phone's
  UPDATE runs both steps on the link the app holds (`crates/wartui-mobile/src/update.rs`).
  `update-device` reads its outcome from the frozen `image` and `trial` of each `Ready` that
  answers its `Identify` polls, never from a log line. Over Bluetooth the P4's reboot and its
  C6's update each drop the link, so it reads them across the reconnects, and nothing resumes a
  partly sent image. An upload the host gives up on before it is verified, the bridge's own image
  or the node image cache's, is ended with `Abort` (`wartui_bridge::pace::abort`).
  → `crates/wartui-app/src/update/bridge.rs` `//!`

The asset names in `release.yml` match the
constants in `crates/wartui-app/src/update/release.rs`, `crates/wartui/src/flash/mod.rs`,
`flash/p4.rs` and `flash/setup.rs`; change them together.
