//! `pineapd`'s recon, as the `pineapple` daemon serves it, read into sightings: pure, with no
//! socket and no clock, so tests feed it pages.
//!
//! **Only what is heard during the run is pushed.** Recon holds every access point since
//! `pineapd` started, newest first. The first page's server time, less [`WATERMARK_BACK_S`], is the
//! run's watermark, and nothing stamped before it is pushed. A poll reads on only while a page's
//! last access point is new since the poll before: no older than that poll's server time, less
//! [`WATERMARK_BACK_S`], nor than the watermark. Recon lists every band, so past the first minute
//! of a drive most of it is newer than the watermark, and paging to it would read [`MAX_PAGES`]
//! every second. [`MAX_PAGES`] bounds a poll after a gap.
//!
//! **An entry is pushed once each time its stamp moves.** The daemon serves the same entry until
//! `pineapd` hears it again, so the last stamp pushed is kept per BSSID and SSID. An entry is
//! forgotten [`FORGET_AFTER_S`] behind the newest server time seen, so the map holds what was heard
//! lately, never a capture's length. An entry stamped that far behind is never pushed either, or a
//! network recon still lists would be pushed again each time it is forgotten, and refused as stale.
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
use wartui_core::source::{Sighting, channel};
use wartui_proto::beacon::visible_ssid;
use wartui_proto::mac::{self, Mac};

use super::security::security;

/// The access points asked for in one page.
pub const PAGE_SIZE: u32 = 64;

/// The most pages read in one poll.
pub const MAX_PAGES: usize = 4;

/// How far the watermark sits behind the first page's server time, in seconds: the stamp's whole
/// second, and one more.
pub const WATERMARK_BACK_S: i64 = 2;

/// How far behind the newest server time an entry is forgotten, in seconds.
pub const FORGET_AFTER_S: i64 = 30;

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

/// A run's reading of recon (the module's `//!`). A new run starts a new one.
pub struct Recon {
    /// Which entries it takes.
    bands: Bands,
    /// Nothing stamped before it is pushed. Set by the run's first page.
    watermark: Option<i64>,
    /// The newest server time seen.
    newest: i64,
    /// The last stamp pushed per BSSID and SSID.
    pushed: HashMap<(Mac, Vec<u8>), i64>,
    /// Pages read in this poll.
    read: usize,
    /// Where this poll's paging stops: the poll before's newest server time, less
    /// [`WATERMARK_BACK_S`]. `None` until a page has been read.
    cursor: Option<i64>,
}

impl fmt::Debug for Recon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recon")
            .field("bands", &self.bands)
            .field("watermark", &self.watermark)
            .field("newest", &self.newest)
            .field("pushed", &self.pushed.len())
            .field("read", &self.read)
            .field("cursor", &self.cursor)
            .finish()
    }
}

impl Recon {
    /// A run's reading of `bands`, with no watermark yet.
    #[must_use]
    pub fn new(bands: Bands) -> Self {
        Self { bands, watermark: None, newest: 0, pushed: HashMap::new(), read: 0, cursor: None }
    }

    /// Start a poll: no page read yet, and paging stops at what the poll before read.
    pub fn begin(&mut self) {
        self.read = 0;
        self.cursor = self.watermark.map(|_| self.newest - WATERMARK_BACK_S);
    }

    /// The watermark, once the first page has set it, in Unix seconds.
    #[must_use]
    pub const fn watermark(&self) -> Option<i64> {
        self.watermark
    }

    /// How many entries it remembers pushing.
    #[must_use]
    pub fn remembered(&self) -> usize {
        self.pushed.len()
    }

    /// The entries of `page` on its bands heard since they were last pushed and since the
    /// watermark, as sightings, noting each as pushed. Counts the page as read in this poll.
    pub fn take(&mut self, page: &Page) -> Vec<Sighting> {
        self.read += 1;
        let watermark = *self.watermark.get_or_insert(page.time - WATERMARK_BACK_S);
        self.newest = self.newest.max(page.time);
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
                if time < watermark || time < self.newest - FORGET_AFTER_S {
                    continue;
                }
                let Some(raw) = decode_hex(beacon.ssid_hex.as_deref().unwrap_or_default()) else {
                    continue;
                };
                let Some(rssi) = beacon.signal.or(device.signal) else { continue };
                let Ok(rssi) = i16::try_from(rssi) else { continue };
                let Ok(freq_mhz) = u16::try_from(freq) else { continue };
                let ssid = visible_ssid(&raw).to_vec();
                let last = self.pushed.entry((bssid, ssid.clone())).or_insert(i64::MIN);
                if *last >= time {
                    continue;
                }
                *last = time;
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
        let forget_before = self.newest - FORGET_AFTER_S;
        self.pushed.retain(|_, &mut time| time >= forget_before);
        taken
    }

    /// Whether the page after `page` is worth asking for in this poll: its last access point is no
    /// older than the watermark or the poll before's newest, there is a next page, and fewer than
    /// [`MAX_PAGES`] were read.
    #[must_use]
    pub fn next_page(&self, page: &Page) -> bool {
        let Some(watermark) = self.watermark else { return false };
        let since = self.cursor.map_or(watermark, |cursor| cursor.max(watermark));
        let recent = page.devices.last().is_some_and(|device| device.time >= since);
        recent && page.page.saturating_add(1) < page.pages && self.read < MAX_PAGES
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
