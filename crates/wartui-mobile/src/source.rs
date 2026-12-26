//! The phone's own scanners as a capture's sources (`docs/sources.md`): its Wi-Fi, 2.4, 5 and
//! 6 GHz, whatever its radio hears, its Bluetooth, which has the run's Bluetooth in place of the
//! nodes for the whole capture, and its cellular radio, which hears cell towers in either scan
//! type.
//!
//! **One handle, a fresh feed per capture.** The phone's adapter pushes into [`PhoneWifi`],
//! [`PhoneBluetooth`] or [`PhoneCell`] for the life of the app, and the app core installs a new
//! `SightingFeed` as each capture starts and clears it as the capture ends. A feed's dropped and
//! refused totals run from when it was made, and the runtime reads them as the run's, so a feed
//! kept across captures would show the last capture's losses on the next. Every handle is one
//! `Scanner`, so the three radios keep to one life.
//!
//! **A result with no feed installed is dropped uncounted.** Between captures nothing records, so
//! there is no run to charge a loss to.
//!
//! **The adapter scans while the installed feed says so** ([`PhoneWifi::next_scanning`],
//! [`PhoneBluetooth::next_scanning`], [`PhoneCell::next_scanning`]), which follows both the
//! runtime's flag and the slot: a cleared slot reads as not scanning.
//!
//! **A result is checked before it is a sighting.** One that is none is counted `invalid` and
//! dropped:
//!
//! - An address that is no address, over Wi-Fi or Bluetooth.
//! - A frequency in no Wi-Fi band. A band is read from the frequency (`.claude/rules/sources.md`),
//!   so a sighting the store could not place in one is never pushed.
//! - A Bluetooth signal of [`NO_RSSI`], the Core Specification's "no reading". Taken as dBm it
//!   would be the strongest sighting there is, and the export places a row by its strongest.
//! - A cell with no full identity (`wartui_core::cell::CellId::new`), or whose signal is missing or
//!   outside [`CELL_DBM`]. Android gives the largest `int` for a signal it does not know.
//!
//! **A Bluetooth name is kept whole up to [`BLUETOOTH_NAME_MAX`].** A node's parser drops one past
//! 29 bytes, since no legacy advertisement holds a longer one and a node's record has no room for
//! it. An extended advertisement carries a longer name, and neither the store nor the export limits
//! one, so an adapter that scans for those loses nothing here. The Android app's scans for legacy
//! ones alone. Past the longest name Bluetooth allows a device it is no name, and it is dropped to
//! empty, as the node drops its own, with the sighting kept.
//!
//! **A cell scan logs nothing of its invalid results, not even how many.** A phone knows most of
//! its neighboring cells by a physical ID alone, so every scan, one each two seconds, has some, and
//! a line for each would bury the log. The [`Tally`] tells the adapter.
//!
//! **No address, SSID, name or cell identity reaches a log**, at any level: a malformed result is
//! counted, never logged with its value, and the `Debug` of no handle and no result prints one.

use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use wartui_core::cell::{CellId, CellTech, OperatorName};
use wartui_core::record::{SourceId, SourceKind, SourceRadio};
use wartui_core::source::{
    DEFAULT_MAX_AGE, Pushed, Sighting, SightingFeed, SourceInfo, SourceState, channel,
};
use wartui_proto::bus::Security;
use wartui_proto::mac;

/// The phone's Wi-Fi source's row key. The fleet is 1.
pub const PHONE_WIFI: SourceId = SourceId(2);

/// The phone's Bluetooth source's row key.
pub const PHONE_BLUETOOTH: SourceId = SourceId(3);

/// The phone's cell source's row key.
pub const PHONE_CELL: SourceId = SourceId(4);

/// The longest name a Bluetooth sighting keeps, in bytes: the Core Specification's limit on a
/// device's name.
pub const BLUETOOTH_NAME_MAX: usize = 248;

/// The signal strength that means none was read (`wartui_proto::hci`, `AdvReport::has_rssi`).
const NO_RSSI: i32 = 127;

/// The signal strengths a cell's reading may have, in dBm. No technology reports one outside them.
const CELL_DBM: RangeInclusive<i32> = -200..=0;

/// The oldest a phone Wi-Fi sighting may be when the engine takes it.
///
/// The feed's default. Android hands back a whole scan's results at its end, so a long scan's
/// first channels may arrive older than this: the bench in `docs/android-app-findings.md` decides
/// whether it widens, and only that bench's figures may widen it.
pub const PHONE_WIFI_MAX_AGE: Duration = DEFAULT_MAX_AGE;

/// The oldest a phone cell sighting may be when the engine takes it.
///
/// The feed's default. Only a bench's figures for how old Android's cell results arrive may widen
/// it.
pub const PHONE_CELL_MAX_AGE: Duration = DEFAULT_MAX_AGE;

/// One access point the phone's scanner heard.
#[derive(Clone, PartialEq, Eq)]
pub struct WifiResult {
    /// Its BSSID, `aa:bb:cc:dd:ee:ff` in either case.
    pub bssid: String,
    /// Its SSID's bytes, empty when hidden.
    pub ssid: Vec<u8>,
    /// Its security, in the node's `AuthMode` vocabulary.
    pub security: Security,
    /// The center frequency it was heard on, in MHz.
    pub freq_mhz: u32,
    /// Its signal strength, in dBm.
    pub rssi: i32,
    /// When it was last heard, in Unix milliseconds on this device's clock.
    pub heard_at_ms: i64,
    /// The roaming consortium element's body, when it sent one.
    pub rcoi: Option<Vec<u8>>,
}

impl fmt::Debug for WifiResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The BSSID and the SSID name a real network (the module's `//!`).
        f.debug_struct("WifiResult")
            .field("freq_mhz", &self.freq_mhz)
            .field("rssi", &self.rssi)
            .field("heard_at_ms", &self.heard_at_ms)
            .finish_non_exhaustive()
    }
}

/// One advertisement the phone's Bluetooth scanner heard.
#[derive(Clone, PartialEq, Eq)]
pub struct BluetoothResult {
    /// The advertiser's address, `aa:bb:cc:dd:ee:ff` in either case.
    pub address: String,
    /// The name it advertised, as its bytes, empty when it sent none.
    pub name: Vec<u8>,
    /// The Bluetooth SIG company identifier from its manufacturer data, when it sent one.
    pub mfgr_id: Option<u16>,
    /// Its signal strength, in dBm.
    pub rssi: i32,
    /// When it was heard, in Unix milliseconds on this device's clock.
    pub heard_at_ms: i64,
}

impl fmt::Debug for BluetoothResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The address and the name are a real device's, often a person's (the module's `//!`).
        f.debug_struct("BluetoothResult")
            .field("mfgr_id", &self.mfgr_id)
            .field("rssi", &self.rssi)
            .field("heard_at_ms", &self.heard_at_ms)
            .finish_non_exhaustive()
    }
}

/// One cell the phone's cellular radio heard, as the platform gave it: an unknown field keeps the
/// value the platform uses for one, and [`PhoneCell::push`] decides what is a sighting.
#[derive(Clone, PartialEq, Eq)]
pub struct CellResult {
    /// Its technology.
    pub tech: CellTech,
    /// Its mobile country code's digits, empty when unknown.
    pub mcc: String,
    /// Its mobile network code's digits, leading zeros kept, empty when unknown.
    pub mnc: String,
    /// Its area code: the LAC on GSM and WCDMA, the TAC on LTE and NR.
    pub area: i64,
    /// Its cell ID.
    pub cell_id: i64,
    /// Its channel number, the ARFCN, UARFCN, EARFCN or NRARFCN, when known.
    pub arfcn: Option<u32>,
    /// Its operator's name, when known.
    pub operator: Option<String>,
    /// Its signal strength, in dBm, when read.
    pub dbm: Option<i32>,
    /// When it was heard, in Unix milliseconds on this device's clock.
    pub heard_at_ms: i64,
}

impl fmt::Debug for CellResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The rest says which tower the operator was near (the module's `//!`).
        f.debug_struct("CellResult")
            .field("tech", &self.tech)
            .field("dbm", &self.dbm)
            .field("heard_at_ms", &self.heard_at_ms)
            .finish_non_exhaustive()
    }
}

/// What a push did with a batch of results ([`PhoneWifi::push`], [`PhoneBluetooth::push`],
/// [`PhoneCell::push`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Queued for the engine.
    pub taken: u32,
    /// Older than the feed's limit already, so refused and counted.
    pub stale: u32,
    /// The feed was full, so dropped and counted.
    pub full: u32,
    /// Not a sighting: an address that is none, a Wi-Fi frequency in no band, a Bluetooth or cell
    /// signal that was not read, or a cell with no full identity.
    pub invalid: u32,
}

/// What the phone's scanners share: who the phone is, and the running capture's feed.
struct Scanner {
    name: String,
    capabilities: String,
    /// The running capture's feed, if any.
    slot: watch::Sender<Option<SightingFeed>>,
}

impl Scanner {
    fn new(name: String, capabilities: String) -> Arc<Self> {
        Arc::new(Self { name, capabilities, slot: watch::Sender::new(None) })
    }

    /// Who the source `id` over `radio` is.
    fn info(&self, id: SourceId, radio: SourceRadio) -> SourceInfo {
        SourceInfo::new(id, SourceKind::Phone, radio, self.name.clone(), self.capabilities.clone())
    }

    /// A fresh feed for `info`'s source, in place of any before it.
    fn install(&self, info: SourceInfo) -> SightingFeed {
        let feed = SightingFeed::new(info);
        self.slot.send_replace(Some(feed.clone()));
        feed
    }

    fn clear(&self) {
        self.slot.send_if_modified(|slot| slot.take().is_some());
    }

    fn installed(&self) -> Option<SightingFeed> {
        self.slot.borrow().clone()
    }

    /// Push each result, a `None` counted invalid. With no feed installed the tally is zero.
    fn push(&self, results: impl Iterator<Item = Option<Sighting>>, now_ms: i64) -> Tally {
        let mut tally = Tally::default();
        let Some(feed) = self.installed() else {
            return tally;
        };
        for result in results {
            let count = match result {
                None => &mut tally.invalid,
                Some(sighting) => match feed.push(sighting, now_ms) {
                    Pushed::Taken => &mut tally.taken,
                    Pushed::Stale => &mut tally.stale,
                    Pushed::Full => &mut tally.full,
                },
            };
            *count = count.saturating_add(1);
        }
        tally
    }

    fn report(&self, state: SourceState) {
        if let Some(feed) = self.slot.borrow().as_ref() {
            feed.report(state);
        }
    }

    fn scanning(&self) -> bool {
        self.slot.borrow().as_ref().is_some_and(|feed| *feed.scanning().borrow())
    }

    async fn next_scanning(&self, was: bool) -> bool {
        let mut slot = self.slot.subscribe();
        loop {
            let feed = slot.borrow_and_update().clone();
            let Some(feed) = feed else {
                if was {
                    return false;
                }
                if slot.changed().await.is_err() {
                    return was;
                }
                continue;
            };
            let mut scanning = feed.scanning();
            if *scanning.borrow_and_update() != was {
                return !was;
            }
            tokio::select! {
                changed = slot.changed() => if changed.is_err() {
                    return was;
                },
                changed = scanning.changed() => if changed.is_err() {
                    // The feed held here keeps its sender, so this is never reached.
                    return was;
                },
            }
        }
    }
}

/// A handle's `Debug`: whether a feed is installed. A feed's own prints its queue, which holds
/// addresses and names.
fn debug_handle(name: &str, scanner: &Scanner, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct(name)
        .field("installed", &scanner.slot.borrow().is_some())
        .finish_non_exhaustive()
}

/// The phone's Wi-Fi scanner as a source, shared by the phone's adapter and the app core. Cheap
/// to clone.
#[derive(Clone)]
pub struct PhoneWifi {
    scanner: Arc<Scanner>,
}

impl fmt::Debug for PhoneWifi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_handle("PhoneWifi", &self.scanner, f)
    }
}

impl PhoneWifi {
    /// The scanner of a phone called `name`, its model, that hears `capabilities`, its bands
    /// (`2.4 5 6 GHz`). No feed is installed.
    #[must_use]
    pub fn new(name: impl Into<String>, capabilities: impl Into<String>) -> Self {
        Self { scanner: Scanner::new(name.into(), capabilities.into()) }
    }

    /// Who the source is, for its `source` row.
    #[must_use]
    pub fn info(&self) -> SourceInfo {
        self.scanner.info(PHONE_WIFI, SourceRadio::Wifi).with_max_age(PHONE_WIFI_MAX_AGE)
    }

    /// A fresh feed for a capture starting, installed in place of any before it, for
    /// `SessionConfig.sources`.
    #[must_use]
    pub fn install(&self) -> SightingFeed {
        self.scanner.install(self.info())
    }

    /// The capture ended: results are dropped until the next [`Self::install`].
    pub fn clear(&self) {
        self.scanner.clear();
    }

    /// The feed installed, for a test to read its totals.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn installed(&self) -> Option<SightingFeed> {
        self.scanner.installed()
    }

    /// Offer one scan's results, as of `now_ms` on this device's clock. Never blocks. With no
    /// feed installed every result is dropped and the tally is zero.
    pub fn push(&self, results: impl IntoIterator<Item = WifiResult>, now_ms: i64) -> Tally {
        let tally = self.scanner.push(results.into_iter().map(wifi_sighting), now_ms);
        if tally.invalid > 0 {
            tracing::debug!(invalid = tally.invalid, "phone Wi-Fi results with no address or band");
        }
        tally
    }

    /// Report what the scanner is doing, to the installed feed. Nothing with none.
    pub fn report(&self, state: SourceState) {
        self.scanner.report(state);
    }

    /// Whether the running capture wants the scanner scanning. `false` with no feed installed.
    #[must_use]
    pub fn scanning(&self) -> bool {
        self.scanner.scanning()
    }

    /// Waits until [`Self::scanning`] differs from `was`, and returns it: the installed feed's
    /// flag moves, or another feed is installed, or the slot is cleared.
    pub async fn next_scanning(&self, was: bool) -> bool {
        self.scanner.next_scanning(was).await
    }
}

/// The phone's Bluetooth scanner as a source, shared by the phone's adapter and the app core.
/// Cheap to clone.
#[derive(Clone)]
pub struct PhoneBluetooth {
    scanner: Arc<Scanner>,
}

impl fmt::Debug for PhoneBluetooth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_handle("PhoneBluetooth", &self.scanner, f)
    }
}

impl PhoneBluetooth {
    /// The scanner of a phone called `name`, its model, that hears `capabilities`
    /// (`Bluetooth LE`). No feed is installed.
    #[must_use]
    pub fn new(name: impl Into<String>, capabilities: impl Into<String>) -> Self {
        Self { scanner: Scanner::new(name.into(), capabilities.into()) }
    }

    /// Who the source is, for its `source` row.
    #[must_use]
    pub fn info(&self) -> SourceInfo {
        self.scanner.info(PHONE_BLUETOOTH, SourceRadio::Bluetooth)
    }

    /// A fresh feed for a capture starting, installed in place of any before it, for
    /// `SessionConfig.sources`, whose `bluetooth_source` is then [`PHONE_BLUETOOTH`].
    #[must_use]
    pub fn install(&self) -> SightingFeed {
        self.scanner.install(self.info())
    }

    /// The capture ended: results are dropped until the next [`Self::install`].
    pub fn clear(&self) {
        self.scanner.clear();
    }

    /// The feed installed, for a test to read its totals.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn installed(&self) -> Option<SightingFeed> {
        self.scanner.installed()
    }

    /// Offer the advertisements heard, as of `now_ms` on this device's clock. Never blocks. With
    /// no feed installed every result is dropped and the tally is zero.
    pub fn push(&self, results: impl IntoIterator<Item = BluetoothResult>, now_ms: i64) -> Tally {
        let tally = self.scanner.push(results.into_iter().map(bluetooth_sighting), now_ms);
        if tally.invalid > 0 {
            tracing::debug!(
                invalid = tally.invalid,
                "phone Bluetooth results with no address or signal"
            );
        }
        tally
    }

    /// Report what the scanner is doing, to the installed feed. Nothing with none.
    pub fn report(&self, state: SourceState) {
        self.scanner.report(state);
    }

    /// Whether the running capture wants the scanner scanning. `false` with no feed installed.
    #[must_use]
    pub fn scanning(&self) -> bool {
        self.scanner.scanning()
    }

    /// Waits until [`Self::scanning`] differs from `was`, and returns it: the installed feed's
    /// flag moves, or another feed is installed, or the slot is cleared.
    pub async fn next_scanning(&self, was: bool) -> bool {
        self.scanner.next_scanning(was).await
    }
}

/// The phone's cellular radio as a source of cell towers, shared by the phone's adapter and the app
/// core. Cheap to clone.
#[derive(Clone)]
pub struct PhoneCell {
    scanner: Arc<Scanner>,
}

impl fmt::Debug for PhoneCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        debug_handle("PhoneCell", &self.scanner, f)
    }
}

impl PhoneCell {
    /// The cellular radio of a phone called `name`, its model, that hears `capabilities`, its
    /// technologies (`GSM, WCDMA, LTE, NR`). No feed is installed.
    #[must_use]
    pub fn new(name: impl Into<String>, capabilities: impl Into<String>) -> Self {
        Self { scanner: Scanner::new(name.into(), capabilities.into()) }
    }

    /// Who the source is, for its `source` row.
    #[must_use]
    pub fn info(&self) -> SourceInfo {
        self.scanner.info(PHONE_CELL, SourceRadio::Cellular).with_max_age(PHONE_CELL_MAX_AGE)
    }

    /// A fresh feed for a capture starting, installed in place of any before it, for
    /// `SessionConfig.sources`.
    #[must_use]
    pub fn install(&self) -> SightingFeed {
        self.scanner.install(self.info())
    }

    /// The capture ended: results are dropped until the next [`Self::install`].
    pub fn clear(&self) {
        self.scanner.clear();
    }

    /// The feed installed, for a test to read its totals.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn installed(&self) -> Option<SightingFeed> {
        self.scanner.installed()
    }

    /// Offer one scan's cells, as of `now_ms` on this device's clock. Never blocks. With no feed
    /// installed every result is dropped and the tally is zero.
    pub fn push(&self, results: impl IntoIterator<Item = CellResult>, now_ms: i64) -> Tally {
        // An invalid result is ordinary here, so none is logged (the module's `//!`).
        self.scanner.push(results.into_iter().map(cell_sighting), now_ms)
    }

    /// Report what the scanner is doing, to the installed feed. Nothing with none.
    pub fn report(&self, state: SourceState) {
        self.scanner.report(state);
    }

    /// Whether the running capture wants the scanner scanning. `false` with no feed installed.
    #[must_use]
    pub fn scanning(&self) -> bool {
        self.scanner.scanning()
    }

    /// Waits until [`Self::scanning`] differs from `was`, and returns it: the installed feed's
    /// flag moves, or another feed is installed, or the slot is cleared.
    pub async fn next_scanning(&self, was: bool) -> bool {
        self.scanner.next_scanning(was).await
    }
}

/// `result` as a sighting, or `None` when its BSSID or frequency is unreadable.
fn wifi_sighting(result: WifiResult) -> Option<Sighting> {
    let WifiResult { bssid, ssid, security, freq_mhz, rssi, heard_at_ms, rcoi } = result;
    let bssid = mac::parse(&bssid)?;
    let channel = channel(freq_mhz)?;
    let freq_mhz = u16::try_from(freq_mhz).ok()?;
    let rssi = dbm(rssi)?;
    Some(Sighting::Wifi { heard_at_ms, bssid, ssid, security, channel, freq_mhz, rssi, rcoi })
}

/// `result` as a sighting, or `None` when its address is unreadable or its signal was not read.
fn bluetooth_sighting(result: BluetoothResult) -> Option<Sighting> {
    let BluetoothResult { address, mut name, mfgr_id, rssi, heard_at_ms } = result;
    let address = mac::parse(&address)?;
    if rssi == NO_RSSI {
        return None;
    }
    if name.len() > BLUETOOTH_NAME_MAX {
        name.clear();
    }
    let rssi = dbm(rssi)?;
    Some(Sighting::Bluetooth { heard_at_ms, address, name, rssi, mfgr_id })
}

/// `result` as a sighting, or `None` when its identity is not whole or its signal is no reading.
fn cell_sighting(result: CellResult) -> Option<Sighting> {
    let CellResult { tech, mcc, mnc, area, cell_id, arfcn, operator, dbm, heard_at_ms } = result;
    let cell = CellId::new(tech, &mcc, &mnc, area, cell_id)?;
    let dbm = i16::try_from(dbm.filter(|dbm| CELL_DBM.contains(dbm))?).ok()?;
    let operator = operator.and_then(OperatorName::new);
    Some(Sighting::Cell { heard_at_ms, cell, arfcn, operator, dbm })
}

/// `rssi` in the width a sighting carries.
fn dbm(rssi: i32) -> Option<i16> {
    i16::try_from(rssi.clamp(i32::from(i16::MIN), i32::from(i16::MAX))).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A locally administered BSSID.
    const BSSID: &str = "02:00:5e:10:44:c0";

    const NOW_MS: i64 = 1_800_000_000_000;

    fn heard(freq_mhz: u32) -> WifiResult {
        WifiResult {
            bssid: BSSID.to_owned(),
            ssid: b"lab".to_vec(),
            security: Security::Wpa3Psk,
            freq_mhz,
            rssi: -61,
            heard_at_ms: NOW_MS,
            rcoi: None,
        }
    }

    fn wifi() -> PhoneWifi {
        PhoneWifi::new("Pixel 9", "2.4 5 6 GHz")
    }

    #[test]
    fn phone_wifi_counts_invalid_when_bssid_is_malformed() {
        let wifi = wifi();
        let feed = wifi.install();
        let malformed = WifiResult { bssid: "02:00:5e:10:44".to_owned(), ..heard(2412) };
        let off_band = heard(3000);
        let tally = wifi.push([malformed, off_band, heard(2412)], NOW_MS);
        assert_eq!(tally, Tally { taken: 1, invalid: 2, ..Tally::default() });
        assert_eq!(feed.drain().sightings.len(), 1);
    }

    #[test]
    fn phone_wifi_drops_results_when_no_feed_is_installed() {
        let wifi = wifi();
        assert_eq!(wifi.push([heard(2412)], NOW_MS), Tally::default());

        // A capture's feed, ended: nothing it held reaches the next.
        let feed = wifi.install();
        wifi.clear();
        assert_eq!(wifi.push([heard(2412)], NOW_MS), Tally::default());
        assert!(feed.drain().sightings.is_empty());
    }

    #[test]
    fn phone_wifi_pushes_6_ghz_sighting_with_its_frequency_and_channel_when_feed_installed() {
        let wifi = wifi();
        let feed = wifi.install();
        assert_eq!(wifi.push([heard(6135)], NOW_MS).taken, 1);

        let drained = feed.drain();
        let [Sighting::Wifi { channel, freq_mhz, bssid, security, .. }] =
            drained.sightings.as_slice()
        else {
            panic!("one Wi-Fi sighting: {:?}", drained.sightings.len());
        };
        assert_eq!((*channel, *freq_mhz), (37, 6135));
        assert_eq!(*bssid, [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0]);
        assert_eq!(*security, Security::Wpa3Psk);
    }

    #[test]
    fn phone_wifi_uses_new_feed_when_installed_again() {
        let wifi = wifi();
        let first = wifi.install();
        let stale = WifiResult { heard_at_ms: NOW_MS - 60_000, ..heard(2412) };
        assert_eq!(wifi.push([stale], NOW_MS).stale, 1);
        assert_eq!(first.drain().refused, 1);

        let second = wifi.install();
        assert_eq!(second.drain().refused, 0, "the losses start again");
    }

    #[tokio::test]
    async fn phone_wifi_wakes_next_scanning_when_new_feed_starts_scanning() {
        let wifi = wifi();
        let feed = wifi.install();
        let waiting = {
            let wifi = wifi.clone();
            tokio::spawn(async move { wifi.next_scanning(false).await })
        };
        tokio::task::yield_now().await;
        feed.set_scanning(true);
        let woken = tokio::time::timeout(Duration::from_secs(5), waiting).await;
        assert!(woken.expect("woken in time").expect("no panic"));
        assert!(wifi.scanning());
    }

    #[tokio::test]
    async fn phone_wifi_reads_not_scanning_when_feed_is_cleared() {
        let wifi = wifi();
        let feed = wifi.install();
        feed.set_scanning(true);
        assert!(wifi.scanning());
        let waiting = {
            let wifi = wifi.clone();
            tokio::spawn(async move { wifi.next_scanning(true).await })
        };
        tokio::task::yield_now().await;
        wifi.clear();
        let woken = tokio::time::timeout(Duration::from_secs(5), waiting).await;
        assert!(!woken.expect("woken in time").expect("no panic"));
        assert!(!wifi.scanning());
        // Reporting with none installed reaches nothing.
        wifi.report(SourceState::Running);
        assert_eq!(feed.drain().reports, 0);
    }
    /// A locally administered address.
    const ADDRESS: &str = "02:00:5E:10:44:C1";

    fn advertised(name: &[u8]) -> BluetoothResult {
        BluetoothResult {
            address: ADDRESS.to_owned(),
            name: name.to_vec(),
            mfgr_id: Some(0x004C),
            rssi: -70,
            heard_at_ms: NOW_MS,
        }
    }

    fn bluetooth() -> PhoneBluetooth {
        PhoneBluetooth::new("Pixel 9", "Bluetooth LE")
    }

    #[test]
    fn phone_bluetooth_names_itself_when_asked_for_its_source_row() {
        let info = bluetooth().info();
        assert_eq!((info.id, info.kind), (SourceId(3), SourceKind::Phone));
        assert_eq!((info.radio, info.max_age), (SourceRadio::Bluetooth, DEFAULT_MAX_AGE));
        assert_eq!((info.name.as_str(), info.capabilities.as_str()), ("Pixel 9", "Bluetooth LE"));
        assert_ne!(PHONE_BLUETOOTH, PHONE_WIFI);
    }

    #[test]
    fn phone_bluetooth_pushes_sighting_with_name_and_company_when_feed_installed() {
        let bluetooth = bluetooth();
        let feed = bluetooth.install();
        assert_eq!(bluetooth.push([advertised(b"tag")], NOW_MS).taken, 1);
        let heard = Sighting::Bluetooth {
            heard_at_ms: NOW_MS,
            address: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC1],
            name: b"tag".to_vec(),
            rssi: -70,
            mfgr_id: Some(0x004C),
        };
        assert_eq!(feed.drain().sightings, [heard]);
    }

    #[test]
    fn phone_bluetooth_counts_invalid_when_address_is_malformed_or_signal_was_not_read() {
        let bluetooth = bluetooth();
        let feed = bluetooth.install();
        let malformed = BluetoothResult { address: "02:00:5E:10:44".to_owned(), ..advertised(b"") };
        let unread = BluetoothResult { rssi: 127, ..advertised(b"") };
        let tally = bluetooth.push([malformed, unread, advertised(b"")], NOW_MS);
        assert_eq!(tally, Tally { taken: 1, invalid: 2, ..Tally::default() });
        assert_eq!(feed.drain().sightings.len(), 1);
    }

    #[test]
    fn phone_bluetooth_drops_name_to_empty_when_longer_than_bluetooth_allows() {
        let bluetooth = bluetooth();
        let feed = bluetooth.install();
        // Past a legacy advertisement's 29 bytes, an extended one's name is kept whole.
        let extended = [b'a'; BLUETOOTH_NAME_MAX];
        let results = [advertised(&extended), advertised(&[b'b'; BLUETOOTH_NAME_MAX + 1])];
        assert_eq!(bluetooth.push(results, NOW_MS).taken, 2);
        let names: Vec<Vec<u8>> = feed
            .drain()
            .sightings
            .into_iter()
            .map(|sighting| match sighting {
                Sighting::Bluetooth { name, .. } => name,
                _ => panic!("a Bluetooth sighting"),
            })
            .collect();
        assert_eq!(names, [extended.to_vec(), Vec::new()]);
    }

    #[test]
    fn phone_bluetooth_drops_results_when_no_feed_is_installed() {
        let bluetooth = bluetooth();
        assert_eq!(bluetooth.push([advertised(b"tag")], NOW_MS), Tally::default());
        let feed = bluetooth.install();
        bluetooth.clear();
        assert_eq!(bluetooth.push([advertised(b"tag")], NOW_MS), Tally::default());
        assert!(feed.drain().sightings.is_empty());
        assert!(bluetooth.installed().is_none());
    }

    #[test]
    fn phone_bluetooth_refuses_sighting_when_older_than_default_limit() {
        let bluetooth = bluetooth();
        let feed = bluetooth.install();
        let old = BluetoothResult { heard_at_ms: NOW_MS - 5_001, ..advertised(b"tag") };
        assert_eq!(bluetooth.push([old], NOW_MS).stale, 1);
        assert_eq!(feed.drain().refused, 1);
        assert_eq!(bluetooth.install().drain().refused, 0, "the losses start again");
    }

    #[tokio::test]
    async fn phone_bluetooth_wakes_next_scanning_when_feed_starts_and_is_cleared() {
        let bluetooth = bluetooth();
        let feed = bluetooth.install();
        for (was, turn) in [(false, "starts"), (true, "is cleared")] {
            let waiting = {
                let bluetooth = bluetooth.clone();
                tokio::spawn(async move { bluetooth.next_scanning(was).await })
            };
            tokio::task::yield_now().await;
            if was {
                bluetooth.clear();
            } else {
                feed.set_scanning(true);
            }
            let woken = tokio::time::timeout(Duration::from_secs(5), waiting).await;
            assert_eq!(woken.expect("woken in time").expect("no panic"), !was, "{turn}");
            assert_eq!(bluetooth.scanning(), !was, "{turn}");
        }
        // Reporting with none installed reaches nothing.
        bluetooth.report(SourceState::Running);
        assert_eq!(feed.drain().reports, 0);
    }

    #[test]
    fn phone_bluetooth_hides_address_and_name_when_debug_printed() {
        let bluetooth = bluetooth();
        let _feed = bluetooth.install();
        let result = advertised(b"kitchen");
        assert_eq!(bluetooth.push([result.clone()], NOW_MS).taken, 1);
        let bytes = format!("{:?}", b"kitchen");
        // An address prints as its text, or as its octets in decimal.
        let bytes = bytes.trim_matches(['[', ']']);
        for printed in [format!("{result:?}"), format!("{bluetooth:?}")] {
            for hidden in [ADDRESS, "44:C1", "kitchen", bytes, "16, 68, 193"] {
                assert!(!printed.contains(hidden), "{hidden} in {printed}");
            }
        }
        assert_eq!(format!("{bluetooth:?}"), "PhoneBluetooth { installed: true, .. }");
    }

    fn phone_cell() -> PhoneCell {
        PhoneCell::new("Pixel 9", "GSM, WCDMA, LTE, NR")
    }

    /// A cell on the test network.
    fn tower() -> CellResult {
        CellResult {
            tech: CellTech::Lte,
            mcc: "001".to_owned(),
            mnc: "01".to_owned(),
            area: 1_234,
            cell_id: 56_789,
            arfcn: Some(5_110),
            operator: Some("Example Mobile".to_owned()),
            dbm: Some(-95),
            heard_at_ms: NOW_MS,
        }
    }

    #[test]
    fn phone_cell_pushes_sighting_when_identity_is_full() {
        let cell = phone_cell();
        let feed = cell.install();
        let info = feed.info();
        assert_eq!((info.id, info.kind), (PHONE_CELL, SourceKind::Phone));
        assert_eq!((info.radio, info.max_age), (SourceRadio::Cellular, PHONE_CELL_MAX_AGE));

        // Android gives a blank name for a neighbor.
        let blank = CellResult { cell_id: 56_790, operator: Some(" ".to_owned()), ..tower() };
        assert_eq!(cell.push([tower(), blank], NOW_MS).taken, 2);
        let id = |cell| CellId::new(CellTech::Lte, "001", "01", 1_234, cell).expect("full");
        let heard = |cell, operator| Sighting::Cell {
            heard_at_ms: NOW_MS,
            cell: id(cell),
            arfcn: Some(5_110),
            operator,
            dbm: -95,
        };
        let named = heard(56_789, OperatorName::new("Example Mobile"));
        assert_eq!(feed.drain().sightings, [named, heard(56_790, None)]);
    }

    #[test]
    fn phone_cell_counts_invalid_when_identity_is_partial() {
        let cell = phone_cell();
        let feed = cell.install();
        let unknown = i64::from(i32::MAX);
        let partial = [
            // A neighbor known by its physical ID alone.
            CellResult { mcc: String::new(), mnc: String::new(), area: unknown, ..tower() },
            CellResult { mcc: String::new(), ..tower() },
            CellResult { mnc: String::new(), ..tower() },
            CellResult { area: unknown, ..tower() },
            CellResult { area: 0, ..tower() },
            CellResult { cell_id: unknown, ..tower() },
            CellResult { cell_id: 0, ..tower() },
            CellResult { tech: CellTech::Nr, cell_id: i64::MAX, ..tower() },
        ];
        let count = u32::try_from(partial.len()).expect("a few");
        assert_eq!(cell.push(partial, NOW_MS), Tally { invalid: count, ..Tally::default() });
        assert!(feed.drain().sightings.is_empty());
    }

    #[test]
    fn phone_cell_counts_invalid_when_signal_is_no_reading() {
        let cell = phone_cell();
        let feed = cell.install();
        // Android's "not known" is the largest `int`, which would win as the strongest.
        let unread = [None, Some(i32::MAX), Some(i32::MIN), Some(1), Some(-201)];
        for dbm in unread {
            assert_eq!(cell.push([CellResult { dbm, ..tower() }], NOW_MS).invalid, 1, "{dbm:?}");
        }
        for dbm in [0, -200] {
            let read = CellResult { dbm: Some(dbm), ..tower() };
            assert_eq!(cell.push([read], NOW_MS).taken, 1, "{dbm}");
        }
        assert_eq!(feed.drain().sightings.len(), 2);
    }

    #[test]
    fn phone_cell_prints_no_identity_when_debugged() {
        let result = CellResult { area: 12_345, cell_id: 6_789_012, heard_at_ms: 7, ..tower() };
        let printed = format!("{result:?}");
        assert_eq!(printed, "CellResult { tech: Lte, dbm: Some(-95), heard_at_ms: 7, .. }");
        let cell = phone_cell();
        let _feed = cell.install();
        assert_eq!(cell.push([CellResult { heard_at_ms: NOW_MS, ..result }], NOW_MS).taken, 1);
        assert_eq!(format!("{cell:?}"), "PhoneCell { installed: true, .. }");
    }

    #[test]
    fn phone_cell_drops_results_when_cleared() {
        let cell = phone_cell();
        assert_eq!(cell.push([tower()], NOW_MS), Tally::default());
        let feed = cell.install();
        cell.clear();
        assert_eq!(cell.push([tower()], NOW_MS), Tally::default());
        assert!(feed.drain().sightings.is_empty());
        assert!(cell.installed().is_none() && !cell.scanning());
    }
}
