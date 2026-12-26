//! What the phone itself knows: where it is, and how it is.
//!
//! [`LocationFeed`] is `wartui_core::feed::FixFeed` over the platform's location services. The
//! feed's rules are its own (`feed.rs` `//!`): a fix ages by when it was taken, on the host's
//! clock, and a mock or coarse fix is refused. [`LocationFeed::push`] stamps arrival with the
//! clock the engine reads, so the phone gives only when the fix was taken. The feed's age limit is
//! `wartui_core::position::DEFAULT_MAX_AGE`, the position chain's.
//!
//! [`HealthFeed`] holds the host's latest health reading, which every capture row records.
//!
//! [`WifiFeed`] is the phone's Wi-Fi scanner as a capture's source, over the app core's
//! `PhoneWifi`, which installs a fresh feed per capture (`wartui_mobile::source`). The phone pushes
//! a scan's results whether or not a capture runs, and scans while [`WifiFeed::scanning`] says so.
//! Security crosses as the node's `AuthMode` ladder ([`WifiSecurity`]), never the platform's string.
//!
//! [`BluetoothFeed`] is the phone's Bluetooth scanner as a capture's source, over the app core's
//! `PhoneBluetooth`, on the same terms. A capture started with Bluetooth takes it from this feed
//! rather than the nodes once it reports [`SourceReport::Running`] (`docs/sources.md` §
//! "Bluetooth").
//!
//! [`CellFeed`] is the phone's cellular radio as a capture's source of cell towers, over the app
//! core's `PhoneCell`, on the same terms, in a capture of either scan type. The phone passes each
//! cell as the platform gave it, and the core drops one that names no tower.
//!
//! Each of the three reports what its scanner is doing as a [`SourceReport`], which has no
//! `Silent`: only the runtime gives that. Each answers a push with a [`SourceTally`].

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use wartui_core::cell;
use wartui_core::feed::{FeedLoss, FeedView, FixFeed, LocationFix, MAX_ACCURACY_M, Pushed};
use wartui_core::health::Health;
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::runtime::now;
use wartui_core::source::{REPORT_EVERY, SourceState};
use wartui_mobile::source::{self, PhoneBluetooth, PhoneCell, PhoneWifi, Tally};
use wartui_proto::bus::Security;

/// One fix from the platform's location services.
#[uniffi::remote(Record)]
pub struct LocationFix {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
    /// Meters above mean sea level, if known.
    pub alt_msl: Option<f64>,
    /// Horizontal accuracy in meters. A fix without one, or worse than
    /// [`max_fix_accuracy_m`], is refused.
    pub accuracy_m: Option<f64>,
    /// When the fix was taken, in Unix milliseconds on this device's clock. Where the platform
    /// stamps satellite time (Android does for GPS fixes), give the wall clock less the fix's age
    /// instead.
    pub at_ms: i64,
    /// Whether the platform marks it a mock location, which is refused.
    pub mock: bool,
}

/// What [`LocationFeed::push`] did with a fix.
#[uniffi::remote(Enum)]
pub enum Pushed {
    /// The fix replaced the one held.
    Taken,
    /// Taken longer ago than the feed's limit, or before the fix held.
    Stale,
    /// The platform marked it a mock location.
    Mock,
    /// Its coordinates name no place on Earth.
    Invalid,
    /// Its accuracy is missing or worse than [`max_fix_accuracy_m`].
    Coarse,
}

/// Why the platform's location services stopped giving fixes.
#[uniffi::remote(Enum)]
pub enum FeedLoss {
    /// The user refused location permission.
    Denied,
    /// The user allowed only approximate location, whose fixes are all too coarse to keep.
    Approximate,
    /// Location services are turned off.
    Disabled,
    /// No provider can place the device.
    Unavailable,
}

/// The feed's state.
#[uniffi::remote(Record)]
pub struct FeedView {
    /// When the held fix was taken, in Unix milliseconds, if one is held.
    pub last_fix_ms: Option<i64>,
    /// Why fixes stopped, until the next one is taken.
    pub loss: Option<FeedLoss>,
    /// Fixes taken.
    pub taken: u64,
    /// Fixes refused.
    pub refused: u64,
    /// Whether the capture wants fixes now.
    pub wanted: bool,
}

/// The worst horizontal accuracy a fix may report and still be taken, in meters
/// (`wartui_core::feed::MAX_ACCURACY_M`).
#[uniffi::export]
#[must_use]
pub fn max_fix_accuracy_m() -> f64 {
    MAX_ACCURACY_M
}

/// The platform's location services, as a capture's position tier.
#[derive(Debug, uniffi::Object)]
pub struct LocationFeed {
    feed: FixFeed,
}

#[uniffi::export]
impl LocationFeed {
    /// A feed for a platform delivering about once a second.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self { feed: FixFeed::new(DEFAULT_MAX_AGE) })
    }

    /// A feed for a platform asked for fixes less often: `max_gap_ms` is the longest gap between
    /// fixes that still counts as one run. Keep it under 5 s, the age a fix is believed to.
    #[uniffi::constructor]
    #[must_use]
    pub fn with_max_gap(max_gap_ms: u32) -> Arc<Self> {
        let gap = Duration::from_millis(u64::from(max_gap_ms));
        Arc::new(Self { feed: FixFeed::new(DEFAULT_MAX_AGE).with_max_gap(gap) })
    }

    /// One fix from the platform, as it arrives. The answer says whether it was taken, and why
    /// not: a mock, coarse or stale fix is refused.
    pub fn push(&self, fix: LocationFix) -> Pushed {
        self.feed.push(fix, now().unix_ms)
    }

    /// The platform stopped giving fixes.
    pub fn lost(&self, why: FeedLoss) {
        self.feed.lost(why);
    }

    /// Whether the capture wants fixes now. Advice: the platform's adapter may ease off while it
    /// is `false`.
    #[must_use]
    pub fn wanted(&self) -> bool {
        *self.feed.wanted().borrow()
    }

    /// Waits until `wanted` differs from `was`, and returns it.
    pub async fn next_wanted(&self, was: bool) -> bool {
        let mut wanted = self.feed.wanted();
        match wanted.wait_for(|now| *now != was).await {
            Ok(now) => *now,
            // The feed holds the sender as long as this object lives.
            Err(_) => was,
        }
    }

    /// The feed's state.
    #[must_use]
    pub fn state(&self) -> FeedView {
        self.feed.view()
    }
}

impl LocationFeed {
    /// The feed, for a capture's position chain.
    pub(crate) fn feed(&self) -> FixFeed {
        self.feed.clone()
    }
}

/// The host's health, as each capture row records it.
#[uniffi::remote(Record)]
pub struct Health {
    /// The Raspberry Pi firmware's `get_throttled` word. `None` off a Pi.
    pub throttled: Option<u32>,
    /// The host's temperature, in thousandths of a degree Celsius: thermal zone 0, or the battery
    /// gauge's on a host with none.
    pub soc_temp_mc: Option<i32>,
    /// Battery voltage in millivolts.
    pub battery_mv: Option<i32>,
    /// Battery current in milliamps, signed as the platform reports it.
    pub battery_ma: Option<i32>,
    /// Battery charge in percent, 0–100; a capture records anything past 100 as unknown.
    pub battery_pct: Option<u8>,
}

/// The host's latest health reading.
#[derive(Debug, uniffi::Object)]
pub struct HealthFeed {
    latest: Arc<Mutex<Health>>,
}

#[uniffi::export]
impl HealthFeed {
    /// A feed holding no reading: every value unread.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self { latest: Arc::default() })
    }

    /// The host's health now; each capture row records the latest.
    pub fn set(&self, health: Health) {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = health;
    }
}

impl HealthFeed {
    /// The latest reading.
    #[must_use]
    pub fn latest(&self) -> Health {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One access point the phone's Wi-Fi scanner heard. Kotlin's and Swift's generated text of one
/// prints its BSSID and SSID, so a log never holds one.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct WifiResult {
    /// Its BSSID, `aa:bb:cc:dd:ee:ff` in either case. One that is no address is counted invalid.
    pub bssid: String,
    /// Its SSID's bytes, empty when hidden.
    pub ssid: Vec<u8>,
    /// Its security, mapped from the platform's description onto the node's ladder.
    pub security: WifiSecurity,
    /// The center frequency it was heard on, in MHz. One in no Wi-Fi band is counted invalid.
    pub freq_mhz: u32,
    /// Its signal strength, in dBm.
    pub rssi: i32,
    /// When it was last heard, in Unix milliseconds on this device's clock: the wall clock less
    /// the result's age on the monotonic clock.
    pub heard_at_ms: i64,
    /// The roaming consortium element's body, verbatim, when it sent one.
    pub rcoi: Option<Vec<u8>>,
}

impl std::fmt::Debug for WifiResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The BSSID and the SSID name a real network, so no log holds either.
        f.debug_struct("WifiResult")
            .field("freq_mhz", &self.freq_mhz)
            .field("rssi", &self.rssi)
            .field("heard_at_ms", &self.heard_at_ms)
            .finish_non_exhaustive()
    }
}

impl From<WifiResult> for source::WifiResult {
    fn from(result: WifiResult) -> Self {
        let WifiResult { bssid, ssid, security, freq_mhz, rssi, heard_at_ms, rcoi } = result;
        Self { bssid, ssid, security: security.into(), freq_mhz, rssi, heard_at_ms, rcoi }
    }
}

/// An access point's security, as the node's `AuthMode` ladder names it. A mode the ladder lacks,
/// such as OWE, is `Undefined`, as the node gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WifiSecurity {
    Open,
    Wep,
    WpaPsk,
    Wpa2Psk,
    WpaWpa2Psk,
    /// `[WPA2]`: WPA2 Enterprise, as the node names it.
    Wpa2Enterprise,
    Wpa3Psk,
    Wpa2Wpa3Psk,
    WapiPsk,
    Undefined,
}

impl From<WifiSecurity> for Security {
    fn from(security: WifiSecurity) -> Self {
        match security {
            WifiSecurity::Open => Self::Open,
            WifiSecurity::Wep => Self::Wep,
            WifiSecurity::WpaPsk => Self::WpaPsk,
            WifiSecurity::Wpa2Psk => Self::Wpa2Psk,
            WifiSecurity::WpaWpa2Psk => Self::WpaWpa2Psk,
            WifiSecurity::Wpa2Enterprise => Self::Wpa2Enterprise,
            WifiSecurity::Wpa3Psk => Self::Wpa3Psk,
            WifiSecurity::Wpa2Wpa3Psk => Self::Wpa2Wpa3Psk,
            WifiSecurity::WapiPsk => Self::WapiPsk,
            WifiSecurity::Undefined => Self::Undefined,
        }
    }
}

/// What one of the phone's scanners says it is doing: its Wi-Fi's, its Bluetooth's or its cells'.
/// Report each change, and again at least every [`source_report_every_ms`]: a source silent for
/// three times that is shown as not answering. No report moves the capture's Bluetooth to the
/// nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SourceReport {
    /// The operator has not turned it on, or the capture does not want it.
    Off,
    /// Its scans deliver results. Over Bluetooth, report it only once a scan has heard something,
    /// and [`Self::Waiting`] until then, so the operator sees a scan that hears nothing.
    Running,
    /// Android held a scan back, as it does one asked for too often, a scan failed and is tried
    /// again, or a Bluetooth scan has heard nothing yet.
    Waiting,
    /// The radio or its scanning, or location services, is switched off. For cells, airplane mode
    /// is on or location is off.
    RadioOff,
    /// A permission its scan needs is not granted: precise location for any of them, and the
    /// Bluetooth scan permission for Bluetooth. The phone gives no results.
    Refused,
    /// The phone has no such radio.
    Absent,
}

impl From<SourceReport> for SourceState {
    fn from(report: SourceReport) -> Self {
        match report {
            SourceReport::Off => Self::Off,
            SourceReport::Running => Self::Running,
            SourceReport::Waiting => Self::Waiting,
            SourceReport::RadioOff => Self::RadioOff,
            SourceReport::Refused => Self::Refused,
            SourceReport::Absent => Self::Absent,
        }
    }
}

/// What [`WifiFeed::push`], [`BluetoothFeed::push`] or [`CellFeed::push`] did with the results
/// given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SourceTally {
    /// Queued for the capture.
    pub taken: u32,
    /// Older than the feed's limit already, so refused.
    pub stale: u32,
    /// The feed was full, so dropped.
    pub full: u32,
    /// Not a sighting: an address that is none, a Wi-Fi frequency in no band, a Bluetooth signal of
    /// 127, which is no reading, or a cell with no full identity or no signal. Most cell scans hold
    /// some of the last.
    pub invalid: u32,
}

impl From<Tally> for SourceTally {
    fn from(tally: Tally) -> Self {
        let Tally { taken, stale, full, invalid } = tally;
        Self { taken, stale, full, invalid }
    }
}

/// The longest any of the phone's scanners goes without reporting its state, in milliseconds
/// (`wartui_core::source::REPORT_EVERY`).
#[uniffi::export]
#[must_use]
pub fn source_report_every_ms() -> u64 {
    u64::try_from(REPORT_EVERY.as_millis()).unwrap_or(u64::MAX)
}

/// The phone's Wi-Fi scanner, as a capture's source. Results pushed while no capture runs are
/// dropped.
#[derive(Debug, uniffi::Object)]
pub struct WifiFeed {
    wifi: PhoneWifi,
}

#[uniffi::export]
impl WifiFeed {
    /// The scanner of a phone called `name`, its model, that hears `capabilities`, its bands
    /// (`2.4 5 6 GHz`). Both go into each capture's source row.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(name: String, capabilities: String) -> Arc<Self> {
        Arc::new(Self { wifi: PhoneWifi::new(name, capabilities) })
    }

    /// One scan's results, as they arrive. The tally says what became of them; all zero while no
    /// capture runs.
    pub fn push(&self, results: Vec<WifiResult>) -> SourceTally {
        self.wifi.push(results.into_iter().map(Into::into), now().unix_ms).into()
    }

    /// What the scanner is doing.
    pub fn report(&self, state: SourceReport) {
        self.wifi.report(state.into());
    }

    /// Whether the running capture wants the scanner scanning.
    #[must_use]
    pub fn scanning(&self) -> bool {
        self.wifi.scanning()
    }

    /// Waits until `scanning` differs from `was`, and returns it.
    pub async fn next_scanning(&self, was: bool) -> bool {
        self.wifi.next_scanning(was).await
    }
}

impl WifiFeed {
    /// The scanner, for the app core.
    pub(crate) fn wifi(&self) -> PhoneWifi {
        self.wifi.clone()
    }
}

/// One advertisement the phone's Bluetooth scanner heard. Kotlin's and Swift's generated text of
/// one prints its address and name, so a log never holds one.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct BluetoothResult {
    /// The advertiser's address, `aa:bb:cc:dd:ee:ff` in either case. One that is no address is
    /// counted invalid.
    pub address: String,
    /// The local name it advertised, as its bytes, empty when it sent none. One past 248 bytes,
    /// the longest Bluetooth allows, is taken as none.
    pub name: Vec<u8>,
    /// The company identifier its manufacturer data starts with, when it sent one.
    pub mfgr_id: Option<u16>,
    /// Its signal strength, in dBm. 127 is no reading, and is counted invalid.
    pub rssi: i32,
    /// When it was heard, in Unix milliseconds on this device's clock: the wall clock less the
    /// result's age on the monotonic clock.
    pub heard_at_ms: i64,
}

impl std::fmt::Debug for BluetoothResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The address and the name are a real device's, so no log holds either.
        f.debug_struct("BluetoothResult")
            .field("mfgr_id", &self.mfgr_id)
            .field("rssi", &self.rssi)
            .field("heard_at_ms", &self.heard_at_ms)
            .finish_non_exhaustive()
    }
}

impl From<BluetoothResult> for source::BluetoothResult {
    fn from(result: BluetoothResult) -> Self {
        let BluetoothResult { address, name, mfgr_id, rssi, heard_at_ms } = result;
        Self { address, name, mfgr_id, rssi, heard_at_ms }
    }
}

/// The phone's Bluetooth scanner, as a capture's source. Results pushed while no capture takes
/// them are dropped.
#[derive(Debug, uniffi::Object)]
pub struct BluetoothFeed {
    bluetooth: PhoneBluetooth,
}

#[uniffi::export]
impl BluetoothFeed {
    /// The scanner of a phone called `name`, its model, that hears `capabilities`
    /// (`Bluetooth LE`). Both go into each capture's source row.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(name: String, capabilities: String) -> Arc<Self> {
        Arc::new(Self { bluetooth: PhoneBluetooth::new(name, capabilities) })
    }

    /// The advertisements heard, as they arrive. The tally says what became of them; all zero
    /// while no capture takes them.
    pub fn push(&self, results: Vec<BluetoothResult>) -> SourceTally {
        self.bluetooth.push(results.into_iter().map(Into::into), now().unix_ms).into()
    }

    /// What the scanner is doing.
    pub fn report(&self, state: SourceReport) {
        self.bluetooth.report(state.into());
    }

    /// Whether the running capture wants the scanner scanning. `false` in a capture started on
    /// Wi-Fi alone.
    #[must_use]
    pub fn scanning(&self) -> bool {
        self.bluetooth.scanning()
    }

    /// Waits until `scanning` differs from `was`, and returns it.
    pub async fn next_scanning(&self, was: bool) -> bool {
        self.bluetooth.next_scanning(was).await
    }
}

impl BluetoothFeed {
    /// The scanner, for the app core.
    pub(crate) fn bluetooth(&self) -> PhoneBluetooth {
        self.bluetooth.clone()
    }
}

/// The cellular technology a cell was heard on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CellTech {
    /// 2G.
    Gsm,
    /// 3G.
    Wcdma,
    /// 4G.
    Lte,
    /// 5G.
    Nr,
}

impl From<CellTech> for cell::CellTech {
    fn from(tech: CellTech) -> Self {
        match tech {
            CellTech::Gsm => Self::Gsm,
            CellTech::Wcdma => Self::Wcdma,
            CellTech::Lte => Self::Lte,
            CellTech::Nr => Self::Nr,
        }
    }
}

/// One cell the phone's cellular radio heard, each field as the platform gave it. One with no full
/// identity, as most neighboring cells are, is counted invalid. Kotlin's and Swift's generated text
/// of one prints its identity, which says where the phone was, so a log never holds one.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct CellResult {
    /// Its technology.
    pub tech: CellTech,
    /// Its mobile country code, three digits. Empty when unknown.
    pub mcc: String,
    /// Its mobile network code, two or three digits, leading zeros kept. Empty when unknown.
    pub mnc: String,
    /// Its area code: the LAC on GSM and WCDMA, the TAC on LTE and NR. Pass on the platform's value
    /// for an unknown one, which is out of range here and counted invalid.
    pub area: i64,
    /// Its cell ID: the CID, or the NCI on NR. An unknown one is passed on as `area`'s is.
    pub cell_id: i64,
    /// Its channel number: the ARFCN, UARFCN, EARFCN or NRARFCN. `None` when unknown.
    pub arfcn: Option<u32>,
    /// Its operator's name. `None`, or blank, when unknown.
    pub operator: Option<String>,
    /// Its signal strength, in dBm. `None`, or outside -200 to 0, is no reading, and is counted
    /// invalid.
    pub dbm: Option<i32>,
    /// When it was heard, in Unix milliseconds on this device's clock: the wall clock less the
    /// result's age on the monotonic clock.
    pub heard_at_ms: i64,
}

impl std::fmt::Debug for CellResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The rest says which tower the phone was near, so no log holds it.
        f.debug_struct("CellResult")
            .field("tech", &self.tech)
            .field("dbm", &self.dbm)
            .field("heard_at_ms", &self.heard_at_ms)
            .finish_non_exhaustive()
    }
}

impl From<CellResult> for source::CellResult {
    fn from(result: CellResult) -> Self {
        let CellResult { tech, mcc, mnc, area, cell_id, arfcn, operator, dbm, heard_at_ms } =
            result;
        Self { tech: tech.into(), mcc, mnc, area, cell_id, arfcn, operator, dbm, heard_at_ms }
    }
}

/// The phone's cellular radio, as a capture's source of cell towers. Results pushed while no
/// capture takes them are dropped.
#[derive(Debug, uniffi::Object)]
pub struct CellFeed {
    cell: PhoneCell,
}

#[uniffi::export]
impl CellFeed {
    /// The cellular radio of a phone called `name`, its model, that hears `capabilities`, its
    /// technologies (`GSM, WCDMA, LTE, NR`). Both go into each capture's source row.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(name: String, capabilities: String) -> Arc<Self> {
        Arc::new(Self { cell: PhoneCell::new(name, capabilities) })
    }

    /// The cells of one scan, as they arrive. The tally says what became of them; all zero while no
    /// capture takes them.
    pub fn push(&self, results: Vec<CellResult>) -> SourceTally {
        self.cell.push(results.into_iter().map(Into::into), now().unix_ms).into()
    }

    /// What the scanner is doing.
    pub fn report(&self, state: SourceReport) {
        self.cell.report(state.into());
    }

    /// Whether the running capture wants the scanner scanning.
    #[must_use]
    pub fn scanning(&self) -> bool {
        self.cell.scanning()
    }

    /// Waits until `scanning` differs from `was`, and returns it.
    pub async fn next_scanning(&self, was: bool) -> bool {
        self.cell.next_scanning(was).await
    }
}

impl CellFeed {
    /// The scanner, for the app core.
    pub(crate) fn cell(&self) -> PhoneCell {
        self.cell.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wartui_core::source::Sighting;

    #[test]
    fn wifi_security_maps_onto_node_security_when_any_variant_is_given() {
        let cases = [
            (WifiSecurity::Open, Security::Open),
            (WifiSecurity::Wep, Security::Wep),
            (WifiSecurity::WpaPsk, Security::WpaPsk),
            (WifiSecurity::Wpa2Psk, Security::Wpa2Psk),
            (WifiSecurity::WpaWpa2Psk, Security::WpaWpa2Psk),
            (WifiSecurity::Wpa2Enterprise, Security::Wpa2Enterprise),
            (WifiSecurity::Wpa3Psk, Security::Wpa3Psk),
            (WifiSecurity::Wpa2Wpa3Psk, Security::Wpa2Wpa3Psk),
            (WifiSecurity::WapiPsk, Security::WapiPsk),
            (WifiSecurity::Undefined, Security::Undefined),
        ];
        for (given, node) in cases {
            assert_eq!(Security::from(given), node, "{given:?}");
        }
    }

    #[test]
    fn wifi_feed_pushes_sighting_with_frequency_when_result_is_6_ghz() {
        let feed = WifiFeed::new("Pixel 9".to_owned(), "2.4 5 6 GHz".to_owned());
        let installed = feed.wifi().install();
        let result = WifiResult {
            // A locally administered BSSID.
            bssid: "02:00:5E:10:44:C0".to_owned(),
            ssid: b"lab".to_vec(),
            security: WifiSecurity::Wpa3Psk,
            freq_mhz: 6135,
            rssi: -70,
            heard_at_ms: now().unix_ms,
            rcoi: None,
        };
        assert_eq!(feed.push(vec![result]).taken, 1);

        let drained = installed.drain();
        let [Sighting::Wifi { channel, freq_mhz, .. }] = drained.sightings.as_slice() else {
            panic!("one Wi-Fi sighting: {}", drained.sightings.len());
        };
        assert_eq!((*channel, *freq_mhz), (37, 6135));
    }

    fn advertised() -> BluetoothResult {
        BluetoothResult {
            // A locally administered address.
            address: "02:00:5E:10:44:C1".to_owned(),
            name: b"kitchen".to_vec(),
            mfgr_id: Some(0x004C),
            rssi: -70,
            heard_at_ms: now().unix_ms,
        }
    }

    #[test]
    fn bluetooth_feed_pushes_sighting_and_tallies_when_capture_takes_it() {
        let feed = BluetoothFeed::new("Pixel 9".to_owned(), "Bluetooth LE".to_owned());
        let none = SourceTally { taken: 0, stale: 0, full: 0, invalid: 0 };
        assert_eq!(feed.push(vec![advertised()]), none, "no capture runs");

        let installed = feed.bluetooth().install();
        let malformed = BluetoothResult { address: "no address".to_owned(), ..advertised() };
        let old = BluetoothResult { heard_at_ms: now().unix_ms - 60_000, ..advertised() };
        let tally = feed.push(vec![advertised(), malformed, old]);
        assert_eq!(tally, SourceTally { taken: 1, stale: 1, full: 0, invalid: 1 });
        feed.report(SourceReport::Running);

        let drained = installed.drain();
        assert_eq!(drained.state, SourceState::Running);
        let [Sighting::Bluetooth { address, name, mfgr_id, rssi, .. }] =
            drained.sightings.as_slice()
        else {
            panic!("one Bluetooth sighting: {}", drained.sightings.len());
        };
        assert_eq!(*address, [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC1]);
        assert_eq!((name.as_slice(), *mfgr_id, *rssi), (&b"kitchen"[..], Some(0x004C), -70));
    }

    #[tokio::test]
    async fn bluetooth_feed_wakes_next_scanning_when_capture_wants_it() {
        let feed = BluetoothFeed::new("Pixel 9".to_owned(), "Bluetooth LE".to_owned());
        assert!(!feed.scanning());
        let installed = feed.bluetooth().install();
        installed.set_scanning(true);
        let woken = tokio::time::timeout(Duration::from_secs(5), feed.next_scanning(false)).await;
        assert!(woken.expect("woken in time"));
        assert!(feed.scanning());
    }

    #[test]
    fn bluetooth_result_hides_address_and_name_when_debug_printed() {
        let printed = format!("{:?}", BluetoothResult { heard_at_ms: 1, ..advertised() });
        assert_eq!(printed, "BluetoothResult { mfgr_id: Some(76), rssi: -70, heard_at_ms: 1, .. }");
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
            heard_at_ms: now().unix_ms,
        }
    }

    #[test]
    fn cell_feed_pushes_sighting_and_tallies_when_capture_takes_it() {
        let feed = CellFeed::new("Pixel 9".to_owned(), "GSM, WCDMA, LTE, NR".to_owned());
        let none = SourceTally { taken: 0, stale: 0, full: 0, invalid: 0 };
        assert_eq!(feed.push(vec![tower()]), none, "no capture runs");

        let installed = feed.cell().install();
        let neighbor = CellResult { mcc: String::new(), mnc: String::new(), ..tower() };
        let old = CellResult { heard_at_ms: now().unix_ms - 60_000, ..tower() };
        let tally = feed.push(vec![tower(), neighbor, old]);
        assert_eq!(tally, SourceTally { taken: 1, stale: 1, full: 0, invalid: 1 });
        feed.report(SourceReport::Running);

        let drained = installed.drain();
        assert_eq!(drained.state, SourceState::Running);
        let [Sighting::Cell { cell, arfcn, operator, dbm, .. }] = drained.sightings.as_slice()
        else {
            panic!("one cell sighting: {}", drained.sightings.len());
        };
        assert_eq!((cell.tech(), cell.mcc(), cell.mnc()), (cell::CellTech::Lte, "001", "01"));
        assert_eq!((cell.area(), cell.cell()), (1_234, 56_789));
        assert_eq!((*arfcn, *dbm), (Some(5_110), -95));
        assert_eq!(operator.as_ref().map(cell::OperatorName::as_str), Some("Example Mobile"));
    }

    #[tokio::test]
    async fn cell_feed_wakes_next_scanning_when_capture_wants_it() {
        let feed = CellFeed::new("Pixel 9".to_owned(), "LTE, NR".to_owned());
        assert!(!feed.scanning());
        let installed = feed.cell().install();
        installed.set_scanning(true);
        let woken = tokio::time::timeout(Duration::from_secs(5), feed.next_scanning(false)).await;
        assert!(woken.expect("woken in time"));
        assert!(feed.scanning());
    }

    #[test]
    fn cell_tech_maps_onto_core_technology_when_any_variant_is_given() {
        for (given, core) in [
            (CellTech::Gsm, cell::CellTech::Gsm),
            (CellTech::Wcdma, cell::CellTech::Wcdma),
            (CellTech::Lte, cell::CellTech::Lte),
            (CellTech::Nr, cell::CellTech::Nr),
        ] {
            assert_eq!(cell::CellTech::from(given), core, "{given:?}");
        }
    }

    #[test]
    fn cell_result_hides_identity_and_operator_when_debug_printed() {
        let printed = format!("{:?}", CellResult { heard_at_ms: 7, ..tower() });
        assert_eq!(printed, "CellResult { tech: Lte, dbm: Some(-95), heard_at_ms: 7, .. }");
    }

    #[test]
    fn health_feed_reads_latest_when_set_after_it_was_made() {
        let feed = HealthFeed::new();
        let reading =
            Health { battery_mv: Some(3_900), battery_pct: Some(76), ..Health::default() };
        feed.set(reading);
        assert_eq!(feed.latest(), reading);
    }

    /// A receiver's fix, mid-ocean, as one `GGA` sentence.
    fn gga() -> Vec<u8> {
        let body = "GPGGA,123519.00,1000.000,N,04000.000,W,1,08,0.9,10.0,M,0.0,M,,";
        let sum = body.bytes().fold(0u8, |sum, byte| sum ^ byte);
        format!("${body}*{sum:02X}").into_bytes()
    }

    #[tokio::test]
    async fn location_feed_wakes_next_wanted_when_wanted_changes() {
        let location = LocationFeed::new();
        let bridge = wartui_core::gps::Gps::bridged(DEFAULT_MAX_AGE);
        let sources = wartui_app::position::Sources {
            bridge: Some(bridge.clone()),
            platform: Some(location.feed()),
            ..Default::default()
        };
        let chain = sources.chain(DEFAULT_MAX_AGE);
        assert!(location.wanted());
        let waiting = {
            let location = Arc::clone(&location);
            tokio::spawn(async move { location.next_wanted(true).await })
        };
        // The bridge's receiver holds a fix run, so the phone's fixes are not wanted.
        let now_ms = now().unix_ms;
        bridge.feed(&gga(), now_ms);
        chain.stand_down(now_ms, true);
        let woken = tokio::time::timeout(Duration::from_secs(5), waiting).await;
        assert!(!woken.expect("woken in time").expect("no panic"));
        assert!(!location.state().wanted);
    }
}
