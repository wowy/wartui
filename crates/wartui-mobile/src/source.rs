//! The phone's own Wi-Fi scanner as a capture's source (`docs/sources.md`): 2.4, 5 and 6 GHz,
//! whatever the phone's radio hears.
//!
//! **One handle, a fresh feed per capture.** The phone's adapter pushes into [`PhoneWifi`] for the
//! life of the app, and the app core installs a new `SightingFeed` as each capture starts and
//! clears it as the capture ends. A feed's dropped and refused totals run from when it was made,
//! and the runtime reads them as the run's, so a feed kept across captures would show the last
//! capture's losses on the next.
//!
//! **A result with no feed installed is dropped uncounted.** Between captures nothing records, so
//! there is no run to charge a loss to.
//!
//! **The adapter scans while the installed feed says so** ([`PhoneWifi::next_scanning`]), which
//! follows both the runtime's flag and the slot: a cleared slot reads as not scanning.
//!
//! **A result is checked before it is a sighting.** A BSSID that is no address, or a frequency in
//! no Wi-Fi band, is counted `invalid` and dropped. A band is read from the frequency
//! (`.claude/rules/sources.md`), so a sighting the store could not place in one is never pushed.
//!
//! **No BSSID or SSID reaches a log**, at any level: a malformed result is counted, never logged
//! with its value, and [`PhoneWifi`]'s and [`WifiResult`]'s `Debug` print neither.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use wartui_core::record::{SourceId, SourceKind, SourceRadio};
use wartui_core::source::{
    DEFAULT_MAX_AGE, Pushed, Sighting, SightingFeed, SourceInfo, SourceState,
};
use wartui_proto::bus::Security;
use wartui_proto::mac;

/// The phone's Wi-Fi source's row key. The fleet is 1.
pub const PHONE_WIFI: SourceId = SourceId(2);

/// The oldest a phone Wi-Fi sighting may be when the engine takes it.
///
/// The feed's default. Android hands back a whole scan's results at its end, so a long scan's
/// first channels may arrive older than this: the bench in `docs/android-app-findings.md` decides
/// whether it widens, and only that bench's figures may widen it.
pub const PHONE_WIFI_MAX_AGE: Duration = DEFAULT_MAX_AGE;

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

/// What [`PhoneWifi::push`] did with a batch of results.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Queued for the engine.
    pub taken: u32,
    /// Older than the feed's limit already, so refused and counted.
    pub stale: u32,
    /// The feed was full, so dropped and counted.
    pub full: u32,
    /// A BSSID that is no address, or a frequency in no Wi-Fi band.
    pub invalid: u32,
}

/// The phone's Wi-Fi scanner as a source, shared by the phone's adapter and the app core. Cheap
/// to clone.
#[derive(Clone)]
pub struct PhoneWifi {
    inner: Arc<Inner>,
}

struct Inner {
    name: String,
    capabilities: String,
    /// The running capture's feed, if any.
    slot: watch::Sender<Option<SightingFeed>>,
}

impl fmt::Debug for PhoneWifi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A feed's `Debug` prints its queue, which holds BSSIDs and SSIDs.
        f.debug_struct("PhoneWifi")
            .field("installed", &self.inner.slot.borrow().is_some())
            .finish_non_exhaustive()
    }
}

impl PhoneWifi {
    /// The scanner of a phone called `name`, its model, that hears `capabilities`, its bands
    /// (`2.4 5 6 GHz`). No feed is installed.
    #[must_use]
    pub fn new(name: impl Into<String>, capabilities: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Inner {
                name: name.into(),
                capabilities: capabilities.into(),
                slot: watch::Sender::new(None),
            }),
        }
    }

    /// Who the source is, for its `source` row.
    #[must_use]
    pub fn info(&self) -> SourceInfo {
        SourceInfo::new(
            PHONE_WIFI,
            SourceKind::Phone,
            SourceRadio::Wifi,
            self.inner.name.clone(),
            self.inner.capabilities.clone(),
        )
        .with_max_age(PHONE_WIFI_MAX_AGE)
    }

    /// A fresh feed for a capture starting, installed in place of any before it, for
    /// `SessionConfig.sources`.
    #[must_use]
    pub fn install(&self) -> SightingFeed {
        let feed = SightingFeed::new(self.info());
        self.inner.slot.send_replace(Some(feed.clone()));
        feed
    }

    /// The capture ended: results are dropped until the next [`Self::install`].
    pub fn clear(&self) {
        self.inner.slot.send_if_modified(|slot| slot.take().is_some());
    }

    /// The feed installed, for a test to read its totals.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn installed(&self) -> Option<SightingFeed> {
        self.inner.slot.borrow().clone()
    }

    /// Offer one scan's results, as of `now_ms` on this device's clock. Never blocks. With no
    /// feed installed every result is dropped and the tally is zero.
    pub fn push(&self, results: impl IntoIterator<Item = WifiResult>, now_ms: i64) -> Tally {
        let mut tally = Tally::default();
        let Some(feed) = self.inner.slot.borrow().clone() else {
            return tally;
        };
        for result in results {
            let count = match sighting(result) {
                None => &mut tally.invalid,
                Some(sighting) => match feed.push(sighting, now_ms) {
                    Pushed::Taken => &mut tally.taken,
                    Pushed::Stale => &mut tally.stale,
                    Pushed::Full => &mut tally.full,
                },
            };
            *count = count.saturating_add(1);
        }
        if tally.invalid > 0 {
            tracing::debug!(invalid = tally.invalid, "phone Wi-Fi results with no address or band");
        }
        tally
    }

    /// Report what the scanner is doing, to the installed feed. Nothing with none.
    pub fn report(&self, state: SourceState) {
        if let Some(feed) = self.inner.slot.borrow().as_ref() {
            feed.report(state);
        }
    }

    /// Whether the running capture wants the scanner scanning. `false` with no feed installed.
    #[must_use]
    pub fn scanning(&self) -> bool {
        self.inner.slot.borrow().as_ref().is_some_and(|feed| *feed.scanning().borrow())
    }

    /// Waits until [`Self::scanning`] differs from `was`, and returns it: the installed feed's
    /// flag moves, or another feed is installed, or the slot is cleared.
    pub async fn next_scanning(&self, was: bool) -> bool {
        let mut slot = self.inner.slot.subscribe();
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

/// `result` as a sighting, or `None` when its BSSID or frequency is unreadable.
fn sighting(result: WifiResult) -> Option<Sighting> {
    let WifiResult { bssid, ssid, security, freq_mhz, rssi, heard_at_ms, rcoi } = result;
    let bssid = mac::parse(&bssid)?;
    let channel = channel(freq_mhz)?;
    let freq_mhz = u16::try_from(freq_mhz).ok()?;
    let rssi = i16::try_from(rssi.clamp(i32::from(i16::MIN), i32::from(i16::MAX))).ok()?;
    Some(Sighting::Wifi { heard_at_ms, bssid, ssid, security, channel, freq_mhz, rssi, rcoi })
}

/// The channel number within its band of a center frequency in MHz, or `None` off every band's
/// 5 MHz grid: 2.4 GHz 1 to 14, the 4.9 GHz band, 5 GHz, and 6 GHz from channel 1 with channel 2
/// at 5935 MHz. Channel 0 is no channel, so 5000 MHz has none.
#[must_use]
pub fn channel(freq_mhz: u32) -> Option<u16> {
    // 2.4 GHz channels sit at 2407 + 5 × channel, every other band's on whole 5 MHz.
    let on_grid = freq_mhz.is_multiple_of(5);
    let number = match freq_mhz {
        2484 => 14,
        2412..=2472 if (freq_mhz - 2407).is_multiple_of(5) => (freq_mhz - 2407) / 5,
        4910..=4980 if on_grid => (freq_mhz - 4000) / 5,
        5005..=5895 if on_grid => (freq_mhz - 5000) / 5,
        5935 => 2,
        5955..=7115 if on_grid => (freq_mhz - 5950) / 5,
        _ => return None,
    };
    u16::try_from(number).ok()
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
    fn channel_reads_number_when_frequency_is_in_each_band() {
        let cases = [
            (2412, 1),
            (2472, 13),
            (2484, 14),
            (4920, 184),
            (5180, 36),
            (5825, 165),
            (5935, 2),
            (5955, 1),
            (6135, 37),
            (7115, 233),
        ];
        for (freq_mhz, number) in cases {
            assert_eq!(channel(freq_mhz), Some(number), "{freq_mhz} MHz");
        }
    }

    #[test]
    fn channel_is_none_when_frequency_is_outside_every_band() {
        for freq_mhz in [0, 2407, 2413, 2477, 2500, 4900, 5000, 5900, 5930, 5950, 7120, 60_480] {
            assert_eq!(channel(freq_mhz), None, "{freq_mhz} MHz");
        }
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
}
