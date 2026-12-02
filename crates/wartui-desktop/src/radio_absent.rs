//! The radio on Android, where wartui runs as a terminal program: none of its own. Android
//! reaches Bluetooth only through an app's Java API, and btleplug's backend there needs an app to
//! start it, so a terminal process has no route to the phone's Bluetooth stack. In the wartui
//! terminal app, wartui reaches it through the app's process instead (`wartui`'s
//! `app_socket::radio`); from any other terminal, such as Termux, the bridge is reached over USB.
//! This radio refuses every call as [`RadioErrorKind::NoAdapter`], in [`UNREACHABLE`]'s words,
//! and lists no bridge.
//!
//! The transport retries a radio that has no adapter, since a desktop's can come back, so the
//! front end refuses a Bluetooth link here before it opens one, in the same words. The refusals
//! below are the backstop. It keeps the names of the radio on btleplug, so the crate's paths hold
//! on every target.

use std::sync::Arc;

use futures_util::FutureExt as _;
use futures_util::future::{self, BoxFuture};
use futures_util::stream::BoxStream;
use wartui_bridge::pipe::{
    Connected, Radio, RadioError, RadioErrorKind, RadioTraits, Recalled, Sighting,
};

// The host compiles this file only for its tests, which read neither.
#[cfg(target_os = "android")]
pub use crate::radio_os::{is_remembered, refused_for_bonding};

/// Why a terminal on Android has no Bluetooth link, and the two ways around it, for the operator.
pub const UNREACHABLE: &str = "only the wartui terminal app reaches the phone's Bluetooth; run \
                                wartui there for --link bluetooth, or reach the bridge over USB \
                                with --link usb";

/// What the driver needs to know of this OS: no pairing runs ahead of a connection, as on every
/// OS but Linux, and it is not macOS.
#[must_use]
pub const fn radio_traits() -> RadioTraits {
    RadioTraits { pairs_on_connect: true, macos: false }
}

/// The radio a terminal on Android has: none.
#[derive(Debug, Default)]
pub struct BleRadio;

/// A new [`BleRadio`], shared the way the Bluetooth transport takes it.
#[must_use]
pub fn ble_radio() -> Arc<dyn Radio> {
    Arc::new(BleRadio)
}

fn refused() -> RadioError {
    RadioError::new(RadioErrorKind::NoAdapter, UNREACHABLE)
}

impl Radio for BleRadio {
    fn traits(&self) -> RadioTraits {
        radio_traits()
    }

    fn recall<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        future::ready(Err(refused())).boxed()
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        future::ready(Err(refused())).boxed()
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        future::ready(()).boxed()
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        future::ready(Ok(Vec::new())).boxed()
    }

    fn connect<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, Result<Connected, RadioError>> {
        future::ready(Err(refused())).boxed()
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        future::ready(()).boxed()
    }
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt as _;
    use wartui_bridge::pipe::{RadioError, RadioErrorKind, RadioTraits};

    use super::{UNREACHABLE, ble_radio};

    fn refusal() -> Option<RadioError> {
        Some(RadioError::new(RadioErrorKind::NoAdapter, UNREACHABLE))
    }

    #[test]
    fn android_radio_refuses_as_no_adapter_when_asked_to_recall_scan_or_connect() {
        let radio = ble_radio();
        let recalled = radio.recall("02:00:5E:10:44:C0").now_or_never();
        assert_eq!(recalled.and_then(Result::err), refusal(), "recall");
        let scanned = radio.scan().now_or_never();
        assert_eq!(scanned.and_then(Result::err), refusal(), "scan");
        let connected = radio.connect("02:00:5E:10:44:C0").now_or_never();
        assert_eq!(connected.and_then(Result::err), refusal(), "connect");
    }

    #[test]
    fn android_radio_lists_no_bridge_when_asked_what_is_known() {
        assert_eq!(ble_radio().known().now_or_never(), Some(Ok(Vec::new())));
    }

    #[test]
    fn android_radio_returns_at_once_when_asked_to_stop_or_abandon() {
        let radio = ble_radio();
        assert_eq!(radio.stop_scan().now_or_never(), Some(()));
        assert_eq!(radio.abandon("02:00:5E:10:44:C0").now_or_never(), Some(()));
    }

    #[test]
    fn android_radio_pairs_on_connect_and_is_not_macos_when_asked_for_traits() {
        let want = RadioTraits { pairs_on_connect: true, macos: false };
        assert_eq!(ble_radio().traits(), want);
    }
}
