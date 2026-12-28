//! What Hak5's `blue5` hears, as the `pineapple` daemon serves it, read into Bluetooth sightings:
//! the Pager's Bluetooth in a USB capture or one with no device, where `blue5` keeps the adapter
//! (`docs/pager-findings.md` § "Bluetooth sightings from the Pager's adapter").
//!
//! [`Heard`] is the reading, pure, with no socket and no clock, so tests feed it pages. [`Poller`]
//! is the rules, stepped with a clock the caller gives. [`Blue5`] runs one on a thread of its own.
//!
//! **It only reads.** It sends `GET` requests to the daemon and touches neither `blue5`, btusb nor
//! uci, so no exit has anything of its own to give back.
//!
//! **LE alone is taken**, `LE-P` and `LE-R`. A node hears no classic Bluetooth, so `BR` is no
//! sighting of a capture's, and the signal of a `DUAL` device may be a classic packet's.
//!
//! **Only what is heard during the run is pushed**, a poll reads on only past what the poll before
//! read, and a clock that steps back starts the reading again ([`super::window`]). The daemon lists
//! every device since `blue5` started.
//!
//! **A device is pushed each time its packet count or its stamp moves.** The stamp is whole
//! seconds, so a packet in the same second moves the count alone. Both are kept per address.
//!
//! **A sighting's time is its stamp's floor**, so the age the feed measures is never understated.
//!
//! **What it says about itself** ([`SourceState`]): `Off` while the run does not want it, and
//! `RadioOff` when `blue5` does not run, scans no LE or has no adapter up, or after
//! [`super::FAILS_BEFORE_OFF`] polls in a row fail. The status is read at the run's start and each
//! [`CHECK_EVERY`]. Otherwise `Running`.
//!
//! The types hold names and addresses, so none prints them in `Debug`.

use std::collections::HashMap;
use std::fmt;
use std::time::Instant;

use serde::{Deserialize, Deserializer};
use tokio::sync::watch;
use wartui_core::record::SourceRadio;
use wartui_core::source::{Sighting, SightingFeed, SourceState};
use wartui_proto::mac::{self, Mac};

use super::daemon::{
    CHECK_EVERY, Daemon, Failures, Polled, Polling, Reporter, fetch, log_step_back,
};
use super::window::Window;

/// Whether `blue5` runs, and what it scans.
pub const STATUS: &str = "/api/recon/bluetooth/status";

/// The devices asked for in one page.
pub const PAGE_SIZE: u32 = 100;

/// The longest name a sighting keeps, in bytes: the Core Specification's limit on a device's name,
/// and the phone's (`wartui_mobile::source`). A longer one is no name, and is dropped to empty.
pub const NAME_MAX: usize = 248;

/// The signal strength that means none was read (`wartui_proto::hci`, `AdvReport::has_rssi`).
const NO_RSSI: i64 = 127;

/// The page of devices numbered `page`.
#[must_use]
pub fn devices_path(page: u32) -> String {
    format!("/api/recon/bluetooth/devices?sort=last&pagesize={PAGE_SIZE}&page={page}")
}

/// One page of `GET /api/recon/bluetooth/devices`. Fields it does not name are ignored.
#[derive(Clone, Deserialize)]
pub struct Page {
    /// Its number, from 0.
    pub page: u32,
    /// How many pages there are.
    pub pages: u32,
    /// The Pager's clock as the daemon answered, in Unix seconds.
    pub time: i64,
    /// The devices, last heard first.
    #[serde(default)]
    pub devices: Vec<Device>,
}

/// A device `blue5` heard.
#[derive(Clone, Deserialize)]
pub struct Device {
    /// Its address, colon-separated.
    #[serde(default)]
    pub mac: String,
    /// What it was heard on: `LE-P` and `LE-R` for LE with a public and a random address, `BR` for
    /// classic, `DUAL` for both.
    #[serde(default, rename = "type")]
    pub kind: String,
    /// Its latest packet's signal, in dBm.
    #[serde(default)]
    pub rssi: Option<i64>,
    /// The packets heard from it.
    #[serde(default)]
    pub packets: u64,
    /// When it was last heard, in Unix seconds.
    #[serde(default)]
    pub last_seen: i64,
    /// Its name, when it is known.
    #[serde(default)]
    pub name: Option<String>,
    /// Its Bluetooth SIG company identifier, when it sent one that fits.
    #[serde(default, deserialize_with = "company")]
    pub company: Option<u16>,
}

/// A company identifier: an integer that fits, and `None` for anything else. One value that does
/// not fit never costs the page.
fn company<'de, D: Deserializer<'de>>(value: D) -> Result<Option<u16>, D::Error> {
    let value = serde_json::Value::deserialize(value)?;
    Ok(value.as_u64().and_then(|id| u16::try_from(id).ok()))
}

/// What `GET /api/recon/bluetooth/status` says. A field it leaves out reads as not scanning.
#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    /// Whether `blue5` runs.
    #[serde(default)]
    pub running: bool,
    /// Its adapter's state, `up` when it is up.
    #[serde(default)]
    pub adapter: String,
    /// Whether it scans LE.
    #[serde(default)]
    pub le_scan: bool,
}

impl Status {
    /// Whether `blue5` hears LE.
    #[must_use]
    pub fn hears(&self) -> bool {
        self.running && self.le_scan && self.adapter == "up"
    }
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
            .field("packets", &self.packets)
            .field("last_seen", &self.last_seen)
            .finish_non_exhaustive()
    }
}

/// A run's reading of the devices (the module's `//!`). A new run starts a new one.
#[derive(Default)]
pub struct Heard {
    window: Window,
    /// Each device's stamp and packet count as last pushed, or as noted when
    /// [`Window::is_old`].
    pushed: HashMap<Mac, (i64, u64)>,
}

impl fmt::Debug for Heard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Heard")
            .field("window", &self.window)
            .field("pushed", &self.pushed.len())
            .finish()
    }
}

impl Heard {
    /// A run's reading, with no watermark yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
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

    /// How many devices it remembers pushing or noting.
    #[must_use]
    pub fn remembered(&self) -> usize {
        self.pushed.len()
    }

    /// The LE devices of `page` heard since they were last pushed and since the watermark, as
    /// sightings, noting each. Counts the page as read in this poll. Starts the reading
    /// again when the page says the clock stepped back.
    pub fn take(&mut self, page: &Page) -> Vec<Sighting> {
        // What is kept from before a step still says which entries have not moved since.
        if let Some(seconds) = self.window.read(page.time) {
            log_step_back(SourceRadio::Bluetooth, seconds);
        }
        let mut taken = Vec::new();
        for device in &page.devices {
            if !matches!(device.kind.as_str(), "LE-P" | "LE-R") {
                continue;
            }
            let Some(address) = mac::parse(&device.mac) else { continue };
            let Some(rssi) = device.rssi.filter(|&rssi| rssi != NO_RSSI) else { continue };
            let Ok(rssi) = i16::try_from(rssi) else { continue };
            if !self.window.takes(device.last_seen) {
                continue;
            }
            let now = (device.last_seen, device.packets);
            let old = self.window.is_old(device.last_seen);
            if self.pushed.insert(address, now) == Some(now) || old {
                continue;
            }
            let name = device.name.as_deref().unwrap_or_default().as_bytes();
            let name = if name.len() > NAME_MAX { &[] } else { name };
            taken.push(Sighting::Bluetooth {
                heard_at_ms: device.last_seen.saturating_mul(1000),
                address,
                name: name.to_vec(),
                rssi,
                mfgr_id: device.company,
            });
        }
        self.pushed.retain(|_, &mut (stamp, _)| self.window.remembers(stamp));
        taken
    }

    /// Whether the page after `page` is worth asking for in this poll ([`Window::next_page`]).
    #[must_use]
    pub fn next_page(&self, page: &Page) -> bool {
        let last = page.devices.last().map(|device| device.last_seen);
        self.window.next_page(page.page, page.pages, last)
    }
}

/// The source's rules (the module's `//!`), stepped with a clock the caller gives.
pub struct Poller<D> {
    feed: SightingFeed,
    scanning: watch::Receiver<bool>,
    reporter: Reporter,
    daemon: D,
    /// Whether the run wanted the source at the last step.
    was_scanning: bool,
    heard: Heard,
    checked_at: Option<Instant>,
    /// Whether `blue5` hears LE, as last read.
    hears: bool,
    failures: Failures,
}

impl<D> fmt::Debug for Poller<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Poller")
            .field("state", &self.reporter.state())
            .field("hears", &self.hears)
            .field("failures", &self.failures)
            .finish_non_exhaustive()
    }
}

impl<D: Daemon> Poller<D> {
    /// The rules for taking what `blue5` hears into `feed`, reading `daemon`.
    #[must_use]
    pub fn new(feed: SightingFeed, daemon: D) -> Self {
        Self {
            scanning: feed.scanning(),
            reporter: Reporter::new(feed.clone()),
            feed,
            daemon,
            was_scanning: false,
            heard: Heard::new(),
            checked_at: None,
            hears: true,
            failures: Failures::new(SourceRadio::Bluetooth),
        }
    }

    /// One step at `now`, whose wall clock is `now_ms`: read the devices if the run wants them, and
    /// report the state at a change or once [`super::REPORT_EVERY`] has passed. Returns the state.
    pub fn step(&mut self, now: Instant, now_ms: i64) -> SourceState {
        let scanning = *self.scanning.borrow();
        let state = if scanning {
            if !self.was_scanning {
                self.heard = Heard::new();
                self.checked_at = None;
                self.failures.reset();
                self.hears = true;
            }
            self.scan(now, now_ms)
        } else {
            SourceState::Off
        };
        self.was_scanning = scanning;
        self.reporter.report(state, now);
        state
    }

    /// Check `blue5` when due, then poll.
    fn scan(&mut self, now: Instant, now_ms: i64) -> SourceState {
        let mut failed = None;
        if self.checked_at.is_none_or(|at| now.duration_since(at) >= CHECK_EVERY) {
            self.checked_at = Some(now);
            match fetch::<Status>(&mut self.daemon, STATUS) {
                Ok(status) => {
                    let hears = status.hears();
                    if hears != self.hears {
                        // The adapter's word is the daemon's own text, so only that it is up.
                        let (running, le_scan) = (status.running, status.le_scan);
                        let adapter_up = status.adapter == "up";
                        tracing::info!(running, adapter_up, le_scan, "blue5's scan");
                    }
                    self.hears = hears;
                }
                Err(failure) => failed = Some(failure),
            }
        }
        if failed.is_none() && self.hears {
            match self.poll(now_ms) {
                Ok(polled) => polled.log(SourceRadio::Bluetooth, self.heard.remembered()),
                Err(failure) => failed = Some(failure),
            }
        }
        self.failures.note(failed.as_ref());
        if !self.hears || self.failures.off() {
            SourceState::RadioOff
        } else {
            SourceState::Running
        }
    }

    /// Read the devices' pages for this poll and push what is new.
    fn poll(&mut self, now_ms: i64) -> Result<Polled, super::daemon::Failure> {
        self.heard.begin();
        let mut polled = Polled::default();
        let mut next = 0;
        loop {
            let page: Page = fetch(&mut self.daemon, &devices_path(next))?;
            polled.push(&self.feed, self.heard.take(&page), now_ms);
            if !self.heard.next_page(&page) {
                return Ok(polled);
            }
            next = page.page.saturating_add(1);
        }
    }
}

/// The source running on a thread of its own, which ends as this is dropped.
#[derive(Debug)]
pub struct Blue5(Polling);

impl Blue5 {
    /// Run the source into `feed`, reading `daemon`, a step each [`super::POLL_EVERY`].
    #[must_use]
    pub fn spawn(feed: SightingFeed, daemon: impl Daemon + Send + 'static) -> Self {
        let mut poller = Poller::new(feed.clone(), daemon);
        Self(Polling::spawn(feed, move |now, now_ms| {
            poller.step(now, now_ms);
        }))
    }

    /// The source's feed, for the session.
    #[must_use]
    pub fn feed(&self) -> SightingFeed {
        self.0.feed()
    }
}
