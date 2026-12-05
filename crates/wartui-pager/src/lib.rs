//! wartui on the WiFi Pineapple Pager: the fleet drawn from `wartui_app::view::View` on the
//! Pager's 480×222 screen with pagerctl, steered with its buttons.
//!
//! It sits on the same core as the terminal view and the phone binding: a capture is a
//! `wartui_app::session::Session`, and what it shows is decided once in `View`. This crate only
//! words it ([`words`]), lays it out ([`screen`]), moves between screens ([`ui`]) and drives the
//! hardware ([`device`]). The layout and the state machine are pure, so tests read frames and
//! effects rather than pixels.
//!
//! It names no `libc`, `ratatui`, `crossterm` or `clap`: `libc` stays in `wartui-desktop` and
//! pagerctl's own, and the Pager has no terminal. CI checks its tree for the 32-bit MIPS target
//! (`.github/workflows/wartui.yml`).

pub mod device;
pub mod fonts;
pub mod screen;
pub mod ui;
pub mod words;
