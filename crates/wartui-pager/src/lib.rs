//! wartui on the WiFi Pineapple Pager: the fleet drawn from `wartui_app::view::View` on the
//! Pager's 480×222 screen with pagerctl, steered with its buttons.
//!
//! It sits on the same core as the terminal view and the phone binding: a capture is a
//! `wartui_app::session::Session`, and what it shows is decided once in `View`. This crate only
//! words it ([`wording`]), lays it out ([`screen`]), moves between screens ([`ui`]), points the
//! map's camera ([`map`]), its streets ([`streets`]) and its WDGWars territories ([`territory`]),
//! paces the map's redraws as the position moves ([`pace`]), carries out what a button asks of the
//! capture ([`steer`]), starts and stops it ([`capture`]), runs a capture's export on its own
//! thread over `wartui_app::capture` ([`captures`]), uploads the loot's captures ([`upload`]),
//! keeps the screen on when asked to ([`awake`]), reads the Pager's own Wi-Fi and Bluetooth as
//! sources beside the nodes ([`source`]) and drives the hardware ([`device`], from [`lights`]). A
//! capture borrows Hak5's `pineapd` for its length, off the device's port and, in prefer 6 GHz, its
//! bands narrowed ([`pineapd`]), and over Bluetooth the Pager's adapter from Hak5's `blue5` and the
//! kernel, all through one helper process ([`adapter`]). It pairs with the device ([`pairing`]).
//! What changes Hak5's daemons goes through one seam ([`shell`]). The layout, the state machine,
//! the pacing, the lights and the screen's rules are pure, so tests read frames, effects and
//! requests rather than pixels.
//!
//! It names no `libc`, `ratatui`, `crossterm` or `clap`: `libc` stays in `wartui-desktop` and
//! pagerctl's own, and the Pager has no terminal. CI checks its tree for the 32-bit MIPS target
//! (`.github/workflows/wartui.yml`).

pub mod adapter;
pub mod awake;
pub mod capture;
pub mod captures;
pub mod device;
pub mod fonts;
pub mod keep;
pub mod lights;
pub mod map;
pub mod pace;
pub mod pairing;
pub mod pineapd;
pub mod screen;
pub mod shell;
pub mod source;
pub mod steer;
pub mod streets;
pub mod territory;
pub mod ui;
pub mod upload;
pub mod wording;
