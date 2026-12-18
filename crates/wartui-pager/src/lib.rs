//! wartui on the WiFi Pineapple Pager: the fleet drawn from `wartui_app::view::View` on the
//! Pager's 480×222 screen with pagerctl, steered with its buttons.
//!
//! It sits on the same core as the terminal view and the phone binding: a capture is a
//! `wartui_app::session::Session`, and what it shows is decided once in `View`. This crate only
//! words it ([`wording`]), lays it out ([`screen`]), moves between screens ([`ui`]), points the
//! map's camera ([`map`]), its streets ([`streets`]) and its WDGWars territories ([`territory`]),
//! carries out what a button asks of the capture ([`steer`]), starts and stops it ([`capture`]),
//! runs a capture's export on its own thread over `wartui_app::capture` ([`captures`]), uploads the
//! loot's captures ([`upload`]), moves Hak5's `pineapd` off the device's port for its length
//! ([`pineapd`]), keeps the screen on when asked to ([`awake`]) and drives the hardware
//! ([`device`], from [`lights`]). Over Bluetooth it borrows the Pager's adapter from Hak5's `blue5`
//! and the kernel ([`adapter`]), and pairs with the device ([`pairing`]). What changes Hak5's
//! daemons goes through one seam ([`shell`]). The layout, the state machine, the lights and the
//! screen's rules are pure, so tests read frames, effects and requests rather than pixels.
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
pub mod lights;
pub mod map;
pub mod pairing;
pub mod pineapd;
pub mod screen;
pub mod shell;
pub mod steer;
pub mod streets;
pub mod territory;
pub mod ui;
pub mod upload;
pub mod wording;
