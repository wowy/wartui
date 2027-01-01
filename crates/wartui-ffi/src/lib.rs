//! The library a phone app loads: the app core, `wartui-mobile`, and what the phone gives it,
//! through UniFFI, for Kotlin and Swift.
//!
//! This is the only crate that names UniFFI. The app's types stay free of it and cross as remote
//! declarations here (`#[uniffi::remote(Record)]`, `#[uniffi::remote(Enum)]`), which repeat each
//! field list, so a field added on one side only fails to compile. It holds no `unsafe` of its
//! own: UniFFI's scaffolding is the only code at the C boundary.
//!
//! | The phone implements | The phone calls |
//! |---|---|
//! | [`RadioDriver`] | [`Radio`]: `heard`, `completed`, `notified`, `dropped` |
//! | [`PickerDriver`], where the OS pairs in a picker | [`Radio::with_picker`], answered through [`Radio`], and `devices_changed` |
//! | (nothing) | [`App`] (`WartuiApp`): `start`, `send`, `model`, `next_model`, `shutdown` |
//! | | [`UsbPorts`]: `new`, `attach`, `detach`, the phone's USB port, which [`App`] opens |
//! | [`SettingsStore`] | [`Settings`]: `open`, `unsaved` |
//! | [`SecretStore`] | |
//! | [`LogSink`] | [`log_to`] |
//! | | [`LocationFeed`]: `push`, `lost`, `wanted`, `next_wanted`, `state` |
//! | | [`max_fix_accuracy_m`], the coarsest fix a `LocationFeed` takes |
//! | | [`HealthFeed`]: `set` |
//! | | [`WifiFeed`]: `push`, `report`, `scanning`, `next_scanning` |
//! | | [`BluetoothFeed`]: `push`, `report`, `scanning`, `next_scanning` |
//! | | [`CellFeed`]: `push`, `report`, `scanning`, `next_scanning` |
//! | | [`source_report_every_ms`], the longest any scanner's feed goes without a report |
//!
//! An app calls [`Radio`], [`UsbPorts`], [`Settings`]' `open`, the five feeds, [`log_to`],
//! [`link_uuids`], [`pairing_uuid`], [`max_fix_accuracy_m`] and [`source_report_every_ms`], and
//! leaves the rest to [`App`] (`app.rs`).
//!
//! Both languages call the app core's `Intent` `WartuiIntent`, the settings form's `Row`
//! `SettingsRow`, the Settings tab's `Group` `SettingsGroup`, and [`App`] `WartuiApp`
//! (`uniffi.toml`).
//!
//! **Threads.** Calls arrive on any thread, a new one each time on Kotlin. Every task runs on the
//! library's one runtime (`runtime`), and no exported function blocks on it: an exported
//! `async fn` awaits a `tokio::sync` primitive, or the handle of work it spawned there.
//!
//! **A call into the phone's code returns at once and never takes the library down.** Each
//! method the phone implements returns a `Result`, so an exception it throws is a value here, and
//! each caller says what it does with one. No lock is held across such a call, but one: a save
//! is in progress across [`SettingsStore::save`] and [`SecretStore::save`], so a `save` that saves
//! the settings itself deadlocks (`wartui_app::settings`, `saved.rs`). A request the phone answers
//! later carries an id, and the answer comes through the object it was asked of.
//!
//! **The binding's own errors are typed values, not sentences**, as in `wartui-app`: each crosses
//! as an enum the phone words. A `String` is a datum, or the detail of a failure from a layer
//! below, in a field named `detail`. The app core's models are worded already (`wartui-mobile`).

mod app;
mod feeds;
mod log;
mod radio;
mod runtime;
mod settings;
mod temp;
#[cfg(feature = "testing")]
mod testing;
mod usb;
mod view;

#[cfg(feature = "testing")]
pub use app::UploadEndpoints;
pub use app::{App, AppConfig, AppError, AppModelNumbered, Rejected};
pub use feeds::{
    BluetoothFeed, BluetoothResult, CellFeed, CellResult, CellTech, HealthFeed, LocationFeed,
    SourceReport, SourceTally, WifiFeed, WifiResult, WifiSecurity, max_fix_accuracy_m,
    source_report_every_ms,
};
pub use log::{LogLevel, LogSink, SinkError, log_to};
pub use radio::{
    Completion, DriverError, Heard, LinkUuids, PickerDriver, Radio, RadioDriver, link_uuids,
    pairing_uuid,
};
pub use settings::{SecretStore, Settings, SettingsStore, StoreFailure};
#[cfg(feature = "testing")]
pub use testing::{ReleaseServer, WireSim};
pub use usb::{UsbError, UsbPorts};

uniffi::setup_scaffolding!();
