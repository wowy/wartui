//! `pineapd`'s recon, as the `pineapple` daemon serves it, read into sightings: pure, with no
//! socket and no clock, so tests feed it pages.
//!
//! **Only what is heard during the run is pushed**, a poll reads on only past what the poll before
//! read, and a clock that steps back starts the reading again ([`super::window`]). Recon holds
//! every access point since `pineapd` started, on every band.
//!
//! **An entry is pushed once each time its stamp moves.** The daemon serves the same entry until
//! `pineapd` hears it again, so the last stamp pushed is kept per BSSID and SSID. One BSSID and SSID
//! can have two entries in a page, so a stamp no newer than the one kept is skipped. Skipping only
//! an equal one would push the two in turn at each poll.
//!
//! **An old clock's stamps are kept apart from the last pushed** ([`Kept`]). They are higher than
//! any the new clock gives, so among the pushed they would skip an entry heard again. They are
//! compared for equality alone, each on its own, since one BSSID and SSID can have an old entry
//! beside one still heard, or several old ones.
//!
//! **A sighting's time is its stamp's floor.** The stamp is whole seconds, so the age the feed
//! measures is never understated.
//!
//! **[`Bands`] says which entries are taken**: every band `pineapd` hears, or 6 GHz alone
//! (`super`'s `//!`). Each entry's frequency names its band, so its channel
//! (`wartui_core::source::channel`, the phone's too) and whether it is a 6 GHz network come from it.
//! An entry off every band's grid is skipped, as the phone counts one invalid.
//!
//! **No security bits is open off 6 GHz, and `[UNDEFINED]` on it** (`super::security`). The daemon
//! leaves `encryption` out when its bitmask is zero. 6 GHz admits no open network, so there no bits
//! means `pineapd` did not read the security. Off 6 GHz it is open, hidden networks included: every
//! hidden 2.4 and 5 GHz BSSID with no bits that the nodes also heard, 7 of 7 in the bench's
//! all-channels capture, the nodes read `[OPEN]` from the beacon (`docs/pager-findings.md`).
//!
//! The types hold SSIDs and BSSIDs, so none prints them in `Debug`.

use std::collections::HashMap;
use std::fmt;
use std::ops::RangeInclusive;

use serde::Deserialize;
use wartui_app::settings::PagerWifiMode;
use wartui_core::record::SourceRadio;
use wartui_core::source::{Sighting, channel};
use wartui_proto::beacon::visible_ssid;
use wartui_proto::mac::{self, Mac};

use super::daemon::log_step_back;
use super::security::security;
use super::window::Window;

/// The access points asked for in one page.
pub const PAGE_SIZE: u32 = 64;

/// The 6 GHz band, in MHz.
pub const SIX_GHZ_MHZ: RangeInclusive<u32> = 5925..=7125;

/// Which of `pineapd`'s entries a run takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bands {
    /// Every band it hears: 2.4, 5 and 6 GHz.
    All,
    /// 6 GHz alone.
    SixGhz,
}

impl Bands {
    /// What `mode` takes, or `None` when it takes nothing.
    #[must_use]
    pub const fn of(mode: PagerWifiMode) -> Option<Self> {
        match mode {
            PagerWifiMode::Off => None,
            PagerWifiMode::AllChannels => Some(Self::All),
            PagerWifiMode::SixGhzOnly => Some(Self::SixGhz),
        }
    }

    /// Whether an entry on `freq_mhz` is taken.
    #[must_use]
    pub fn takes(self, freq_mhz: u32) -> bool {
        match self {
            Self::All => true,
            Self::SixGhz => SIX_GHZ_MHZ.contains(&freq_mhz),
        }
    }
}

/// One page of `GET /api/recon/wifi/devices`. Fields it does not name are ignored.
#[derive(Clone, Deserialize)]
pub struct Page {
    /// Its number, from 0.
    pub page: u32,
    /// How many pages there are.
    pub pages: u32,
    /// The Pager's clock as the daemon answered, in Unix seconds.
    pub time: i64,
    /// The access points, newest first.
    #[serde(default)]
    pub devices: Vec<Device>,
}

/// An access point in recon.
#[derive(Clone, Deserialize)]
pub struct Device {
    /// Its BSSID, uppercase and colon-separated.
    #[serde(default)]
    pub mac: String,
    /// When it was last heard, in Unix seconds.
    #[serde(default)]
    pub time: i64,
    /// Its frequency, in MHz, for a beacon that names none.
    #[serde(default)]
    pub freq: Option<u32>,
    /// Its signal, in dBm, for a beacon that names none.
    #[serde(default)]
    pub signal: Option<i64>,
    /// One entry per SSID it beaconed.
    #[serde(default)]
    pub beacons: Vec<Beacon>,
}

/// One SSID an access point beaconed.
#[derive(Clone, Deserialize)]
pub struct Beacon {
    /// The SSID's bytes, as hex: empty when hidden.
    #[serde(default)]
    pub ssid_hex: Option<String>,
    /// The frequency it was heard on, in MHz.
    #[serde(default)]
    pub freq: Option<u32>,
    /// Its signal, in dBm.
    #[serde(default)]
    pub signal: Option<i64>,
    /// When this SSID was last heard, in Unix seconds.
    #[serde(default)]
    pub time: Option<i64>,
    /// `pineapd`'s security bitmask (`super::security`).
    #[serde(default)]
    pub encryption: Option<u64>,
}

impl fmt::Debug for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page")
            .field("page", &self.page)
            .field("pages", &self.pages)
            .field("time", &self.time)
            .field("devices", &self.devices.len())
            .finish()
    }
}

impl fmt::Debug for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Device")
            .field("time", &self.time)
            .field("beacons", &self.beacons.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Beacon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Beacon")
            .field("freq", &self.freq)
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

/// The stamps kept for one BSSID and SSID.
#[derive(Default)]
struct Kept {
    /// The last pushed since the clock last stepped back.
    pushed: Option<i64>,
    /// Those an old clock gave ([`Window::is_old`]).
    old: Vec<i64>,
}

/// A run's reading of recon (the module's `//!`). A new run starts a new one.
pub struct Recon {
    /// Which entries it takes.
    bands: Bands,
    window: Window,
    /// What is kept per BSSID and SSID.
    kept: HashMap<(Mac, Vec<u8>), Kept>,
}

impl fmt::Debug for Recon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recon")
            .field("bands", &self.bands)
            .field("window", &self.window)
            .field("kept", &self.kept.len())
            .finish()
    }
}

impl Recon {
    /// A run's reading of `bands`, with no watermark yet.
    #[must_use]
    pub fn new(bands: Bands) -> Self {
        Self { bands, window: Window::default(), kept: HashMap::new() }
    }

    /// Start a poll: no page read yet, and paging stops at what the poll before read.
    pub fn begin(&mut self) {
        self.window.begin();
    }

    /// The watermark, once the first page has set it, in Unix seconds.
    #[must_use]
    pub const fn watermark(&self) -> Option<i64> {
        self.window.watermark()
    }

    /// How many entries it remembers pushing or noting.
    #[must_use]
    pub fn remembered(&self) -> usize {
        self.kept.len()
    }

    /// The entries of `page` on its bands heard since they were last pushed and since the
    /// watermark, as sightings, noting each. Counts the page as read in this poll. Starts the
    /// reading again when the page says the clock stepped back.
    pub fn take(&mut self, page: &Page) -> Vec<Sighting> {
        if let Some(seconds) = self.window.read(page.time) {
            log_step_back(SourceRadio::Wifi, seconds);
            for kept in self.kept.values_mut() {
                kept.old.extend(kept.pushed.take());
            }
        }
        let mut taken = Vec::new();
        for device in &page.devices {
            let Some(bssid) = mac::parse(&device.mac) else { continue };
            for beacon in &device.beacons {
                let Some(freq) = beacon.freq.or(device.freq) else { continue };
                if !self.bands.takes(freq) {
                    continue;
                }
                let Some(channel) = channel(freq) else { continue };
                let Some(time) = beacon.time else { continue };
                if !self.window.takes(time) {
                    continue;
                }
                let Some(raw) = decode_hex(beacon.ssid_hex.as_deref().unwrap_or_default()) else {
                    continue;
                };
                let Some(rssi) = beacon.signal.or(device.signal) else { continue };
                let Ok(rssi) = i16::try_from(rssi) else { continue };
                let Ok(freq_mhz) = u16::try_from(freq) else { continue };
                let ssid = visible_ssid(&raw).to_vec();
                let kept = self.kept.entry((bssid, ssid.clone())).or_default();
                if kept.old.contains(&time) || kept.pushed >= Some(time) {
                    continue;
                }
                if self.window.is_old(time) {
                    kept.old.push(time);
                    continue;
                }
                kept.pushed = Some(time);
                taken.push(Sighting::Wifi {
                    heard_at_ms: time.saturating_mul(1000),
                    bssid,
                    ssid,
                    security: security(beacon.encryption.unwrap_or(0), SIX_GHZ_MHZ.contains(&freq)),
                    channel,
                    freq_mhz,
                    rssi,
                    rcoi: None,
                });
            }
        }
        self.kept.retain(|_, kept| {
            kept.pushed = kept.pushed.filter(|&time| self.window.remembers(time));
            kept.old.retain(|&time| self.window.remembers(time));
            kept.pushed.is_some() || !kept.old.is_empty()
        });
        taken
    }

    /// Whether the page after `page` is worth asking for in this poll ([`Window::next_page`]).
    #[must_use]
    pub fn next_page(&self, page: &Page) -> bool {
        let last = page.devices.last().map(|device| device.time);
        self.window.next_page(page.page, page.pages, last)
    }
}

/// `hex`'s bytes, or `None` when it is not whole pairs of hex digits.
fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    hex.as_bytes()
        .chunks(2)
        .map(|pair| std::str::from_utf8(pair).ok().and_then(mac::pair))
        .collect()
}
