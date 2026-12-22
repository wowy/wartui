//! The headless app layer a front end binds to: the TUI on a desktop, and an app on a phone.
//!
//! It holds what a front end does beyond drawing: the operator's settings, their rules, where
//! they are stored and the one path that writes them ([`settings`]), and the capture it runs,
//! assembled, followed and stopped the same way whatever starts it ([`session`]), a bridge and its
//! nodes shown before any capture, with no file ([`watch`]), what a capture is named, the
//! captures in a directory, newest first, with their size, start, uploads and exports, deleted
//! with their exports, and one written as a WiGLE CSV ([`capture`]), the space left on the disk
//! holding one ([`disk`]), what it asks a bridge
//! outside a capture: its status, a setting, a Bluetooth pairing, a power-cycle ([`ops`]),
//! where its rows are placed, the position chain's order and the wait for a fix ([`position`]),
//! what a fleet view shows of a capture's snapshot, as plain data ([`view`]), a capture sent
//! to WDGWars and WiGLE once the operator has said yes, alone or with every capture not yet sent,
//! from prepare to each site's outcome ([`upload`]), WDGWars' territories near the map, fetched
//! one region at a time into the territory database, and which region a map view asks for next
//! ([`territory`]), a capture written out as a
//! WiGLE CSV and what its reports call its nodes ([`export`]), a capture's trail read for a map
//! while it is on screen ([`follow`]), the limits OpenFreeMap's terms set on keeping its street
//! tiles for offline use, and the box one keep covers ([`openfreemap`]), the nodes and the bridge
//! updated over the link, from images checked before they are sent ([`update`]), and the local
//! time, by the system's newest zone rules ([`zone`]).
//! It words nothing for the operator, so each front end says what happened in its own way.
//!
//! It compiles for a phone, so it names no desktop I/O library and no terminal. The desktop's
//! `wartui.toml` file is a [`settings::SettingsStore`] in `wartui-desktop`.

pub mod capture;
pub mod disk;
pub mod export;
pub mod follow;
pub(crate) mod http;
pub mod openfreemap;
pub mod ops;
pub mod position;
pub mod session;
pub mod settings;
pub mod territory;
pub mod update;
pub mod upload;
pub mod view;
pub mod watch;
pub mod zone;

pub use http::agent;

/// What every request wartui sends names itself as: the app and the release that built it,
/// and nothing about the device, the operating system or the operator.
pub(crate) const USER_AGENT: &str = concat!("wartui/", env!("CARGO_PKG_VERSION"));
