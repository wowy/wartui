//! What only a desktop does, under the portable crates: the host's serial ports ([`serial`]), the
//! puck reader and its receiver search ([`gps`], [`discover`]), the Bluetooth radio ([`radio`]),
//! BlueZ pairing on Linux (`bluez`), the host's own health ([`health`]), the `wartui.toml` file
//! the settings are kept in and the state directory beside it ([`config`]), whether the host's
//! clock is right ([`clock`]), the log file a front end writes ([`log`]) and the stop signals a
//! front end exits cleanly on ([`Terminate`]).
//!
//! `wartui-bridge`, `wartui-core` and `wartui-app` compile for a phone, so they name no desktop I/O
//! library. They reach the OS through traits (`wartui_bridge::pipe::Ports`,
//! `wartui_bridge::pipe::Radio`, [`wartui_app::settings::SettingsStore`]) and an injected
//! [`wartui_core::health::HealthReader`], and a host port's GPS reader drives a
//! [`wartui_core::Gps`] from outside. This is the one host crate that names `serialport`,
//! `btleplug`, `dbus` or `libc`, and the desktop front ends (`wartui`, `wartui-pager`) plug it in.

#[cfg(target_os = "linux")]
pub mod bluez;
pub mod clock;
pub mod config;
pub mod discover;
pub mod gps;
pub mod health;
pub mod log;
pub mod radio;
pub mod serial;
pub mod terminate;

pub use radio::{BleRadio, ble_radio, is_remembered, radio_traits, refused_for_bonding};
pub use serial::{SerialPorts, serial_ports};
pub use terminate::Terminate;
