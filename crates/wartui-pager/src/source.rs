//! The Pager's own Wi-Fi as a capture's source, read from Hak5's `pineapd`
//! (`docs/pager-findings.md` § "6 GHz Wi-Fi from the Pager's radio").
//!
//! **It reads `pineapd`'s recon through the `pineapple` daemon's API**, a `GET` on its socket each
//! [`POLL_EVERY`]. `pineapd` hops every channel of the MT7921U's three bands by default and keeps
//! what it hears whether or not it logs it. `pineapd`'s own query client, `_pineap`, costs a fifth
//! of the core to start each time, and its socket speaks an undocumented protocol. A request to the
//! daemon costs it 5 to 6% of the core at this rate, and `std`'s Unix socket reaches it with no
//! `libc` and no `unsafe`.
//!
//! **The source only reads.** It sends `GET` requests and runs `iw` to list radios, so no exit, a
//! `SIGKILL` included, has anything of its own to give back.
//!
//! **Two modes, `[pager] wifi`** ([`Bands`]):
//!
//! - **All channels takes every band `pineapd` hears**, as the phone's Wi-Fi source does. The
//!   engine deduplicates each source on its own, so a network the fleet hears is stored under both,
//!   once per window each. It changes nothing on the Pager.
//! - **6 GHz only takes 6 GHz alone.** `pineapd` gives each channel 200 ms in a hop of 95, so a
//!   6 GHz channel comes round every 20 s, and the capture holds `pineapd`'s 6 GHz radio to 6 GHz
//!   for its length to come round in 12. That narrowing is the adapter helper's, which gives it back
//!   on every exit (`crate::adapter`), never the source's. The radio's 2.4 and 5 GHz sightings are
//!   then gone, and those of `pineapd`'s other radios are networks the fleet hears, so it takes
//!   none.
//!
//! **The feed keeps its 5 s limit.** Read each second, an entry was 0 to 2 s old at the read on the
//! bench, and its stamp is whole seconds ([`recon`]).
//!
//! **What it says about itself** ([`SourceState`]): `Off` while the run does not want it. In 6 GHz
//! only, `Absent` when no radio on the Pager lists a 6 GHz channel, and `RadioOff` when no
//! interface `pineapd` runs hops 6 GHz. A `bands` of `6` alone, the helper's narrowing, lists 6 GHz
//! and so hops it; an interface whose `bands` lacks `6` is the operator's choice, which the helper
//! leaves alone. In all channels, `Absent` when no interface `pineapd` lists sits on a radio, and
//! `RadioOff` when none of those is enabled. Either mode is `RadioOff` after [`FAILS_BEFORE_OFF`]
//! polls in a row fail. Otherwise `Running`. The interfaces are checked at the run's start and each
//! [`CHECK_EVERY`]. `pineapd` restarts for a capture's GPS and bands before the link opens, and the
//! source polls only once the session scans, so the restart costs no poll. One failure is still not
//! enough, should a restart run late.
//!
//! **No SSID, BSSID or answer reaches a log**, at any level: a poll logs counts and ages, and a
//! failure its kind. A JSON error's text can quote a value, so only its category and place are
//! logged.
//!
//! **What it shares with the Pager's Bluetooth** ([`bluetooth`], its own source) is in [`daemon`]:
//! the socket, the count of failures, the reports and the thread. Which entries are new and how far
//! a poll reads, for this source and `blue5`'s, are in [`window`].
//!
//! [`Poller`] is the rules, stepped with a clock the caller gives, so tests drive it without
//! sleeping. [`PagerWifi`] runs one on a thread of its own.

pub mod blue5;
pub mod bluetooth;
pub mod daemon;
pub mod recon;
pub mod security;
pub mod window;

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::sync::watch;
use wartui_app::settings::PagerWifiMode;
use wartui_core::record::{SourceId, SourceKind, SourceRadio};
use wartui_core::source::{SightingFeed, SourceInfo, SourceState};

use crate::shell::{Limits, Shell, System};
pub use bluetooth::{PAGER_BLUETOOTH, PagerBluetooth};
pub use daemon::{
    ANSWER_CAP, ANSWER_WITHIN, Answer, Api, CHECK_EVERY, Daemon, FAILS_BEFORE_OFF, POLL_EVERY,
    REPORT_EVERY, parse_answer,
};
use daemon::{Failure, Failures, Polled, Polling, Reporter, fetch};
pub use recon::Bands;
use recon::{PAGE_SIZE, Page, Recon, SIX_GHZ_MHZ};

/// The source's row key. The fleet is 1, and the Pager's Bluetooth takes 3.
pub const PAGER_WIFI: SourceId = SourceId(2);

/// The kernel's sysfs, where the radios and the interfaces are listed.
pub const SYSFS: &str = "/sys";

/// The interfaces `pineapd` runs, and the bands each hops.
pub const INTERFACES: &str = "/api/pineap/interfaces/get";

/// The longest `iw` is waited for.
const IW_WITHIN: Duration = Duration::from_secs(2);

/// The page of recon numbered `page`.
#[must_use]
pub fn recon_path(page: u32) -> String {
    format!("/api/recon/wifi/devices?type=ap&pagesize={PAGE_SIZE}&page={page}")
}

/// Whether `iw`'s list of a radio's channels, from `iw phy <phy> channels` or `iw phy <phy> info`,
/// holds a 6 GHz frequency not marked `(disabled)`.
#[must_use]
pub fn lists_6ghz(text: &str) -> bool {
    text.lines().any(|line| {
        let Some(rest) = line.trim_start().strip_prefix('*') else { return false };
        let mut words = rest.split_whitespace();
        let (Some(number), Some("MHz")) = (words.next(), words.next()) else { return false };
        let whole = number.split('.').next().unwrap_or(number);
        whole.parse::<u32>().is_ok_and(|freq| SIX_GHZ_MHZ.contains(&freq))
            && !line.contains("(disabled)")
    })
}

/// An interface `pineapd` runs, as the daemon lists it.
#[derive(Debug, Deserialize)]
struct Interface {
    device: String,
    #[serde(default)]
    disable: bool,
    #[serde(default)]
    bands: String,
}

/// The source's rules (the module's `//!`), stepped with a clock the caller gives.
pub struct Poller<D, S> {
    bands: Bands,
    feed: SightingFeed,
    scanning: watch::Receiver<bool>,
    reporter: Reporter,
    daemon: D,
    shell: S,
    sysfs: PathBuf,
    /// Whether the run wanted the source at the last step.
    was_scanning: bool,
    recon: Recon,
    checked_at: Option<Instant>,
    /// No radio the source could read is there: in 6 GHz only, none lists a 6 GHz channel, and in
    /// all channels, no interface `pineapd` lists sits on one.
    absent: bool,
    /// An interface `pineapd` runs hops what the source reads.
    hops: bool,
    /// The interface found hopping at the last check, for the log: `None` before one.
    hopping: Option<Option<String>>,
    failures: Failures,
    /// Whether each radio lists a 6 GHz channel, read once.
    phys: HashMap<String, bool>,
}

impl<D, S> fmt::Debug for Poller<D, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Poller")
            .field("bands", &self.bands)
            .field("state", &self.reporter.state())
            .field("absent", &self.absent)
            .field("hops", &self.hops)
            .field("failures", &self.failures)
            .finish_non_exhaustive()
    }
}

impl<D: Daemon, S: Shell> Poller<D, S> {
    /// The rules for taking `bands` into `feed`, reading `daemon`, running `iw` through `shell`,
    /// and the radios and interfaces under `sysfs`.
    #[must_use]
    pub fn new(
        bands: Bands,
        feed: SightingFeed,
        daemon: D,
        shell: S,
        sysfs: impl Into<PathBuf>,
    ) -> Self {
        let scanning = feed.scanning();
        Self {
            bands,
            reporter: Reporter::new(feed.clone()),
            feed,
            scanning,
            daemon,
            shell,
            sysfs: sysfs.into(),
            was_scanning: false,
            recon: Recon::new(bands),
            checked_at: None,
            absent: false,
            hops: true,
            hopping: None,
            failures: Failures::new(SourceRadio::Wifi),
            phys: HashMap::new(),
        }
    }

    /// One step at `now`, whose wall clock is `now_ms`: read recon if the run wants it, and report
    /// the state at a change or once [`REPORT_EVERY`] has passed. Returns the state.
    pub fn step(&mut self, now: Instant, now_ms: i64) -> SourceState {
        let scanning = *self.scanning.borrow();
        let state = if scanning {
            if !self.was_scanning {
                self.recon = Recon::new(self.bands);
                self.checked_at = None;
                self.failures.reset();
                self.hops = true;
                self.hopping = None;
            }
            self.scan(now, now_ms)
        } else {
            SourceState::Off
        };
        self.was_scanning = scanning;
        self.reporter.report(state, now);
        state
    }

    /// Check the radios when due, then poll.
    fn scan(&mut self, now: Instant, now_ms: i64) -> SourceState {
        let mut failed = None;
        if self.checked_at.is_none_or(|at| now.duration_since(at) >= CHECK_EVERY) {
            self.checked_at = Some(now);
            if let Err(failure) = self.check() {
                failed = Some(failure);
            }
        }
        if self.absent {
            return SourceState::Absent;
        }
        if failed.is_none() && self.hops {
            match self.poll(now_ms) {
                Ok(polled) => polled.log(SourceRadio::Wifi, self.recon.remembered()),
                Err(failure) => failed = Some(failure),
            }
        }
        self.failures.note(failed.as_ref());
        if !self.hops || self.failures.off() { SourceState::RadioOff } else { SourceState::Running }
    }

    /// Read recon's pages for this poll and push what is new.
    fn poll(&mut self, now_ms: i64) -> Result<Polled, Failure> {
        self.recon.begin();
        let mut polled = Polled::default();
        let mut next = 0;
        loop {
            let page: Page = fetch(&mut self.daemon, &recon_path(next))?;
            polled.push(&self.feed, self.recon.take(&page), now_ms);
            if !self.recon.next_page(&page) {
                return Ok(polled);
            }
            next = page.page.saturating_add(1);
        }
    }

    /// Check the radios and the interfaces `pineapd` runs for one the source reads (the module's
    /// `//!`), setting [`Self::absent`] and [`Self::hops`]. Logs which one when that changes.
    fn check(&mut self) -> Result<(), Failure> {
        let hopping = match self.bands {
            Bands::SixGhz => {
                // Nothing to ask the daemon with no radio to hear it.
                self.absent = !self.any_radio_has_6ghz();
                if self.absent {
                    return Ok(());
                }
                self.hops_6ghz()?
            }
            Bands::All => {
                let (on_a_radio, hopping) = self.hops_any()?;
                self.absent = !on_a_radio;
                hopping
            }
        };
        if self.hopping.as_ref() != Some(&hopping) {
            match &hopping {
                Some(device) => tracing::info!(device, bands = ?self.bands, "pineapd hops"),
                None => tracing::info!(bands = ?self.bands, "no interface pineapd runs hops"),
            }
        }
        self.hops = hopping.is_some();
        self.hopping = Some(hopping);
        Ok(())
    }

    /// The first interface `pineapd` runs that is enabled, hops 6 GHz, and sits on a radio that
    /// lists a 6 GHz channel.
    fn hops_6ghz(&mut self) -> Result<Option<String>, Failure> {
        let interfaces: Vec<Interface> = fetch(&mut self.daemon, INTERFACES)?;
        for interface in interfaces {
            let six = interface.bands.split(',').any(|band| band.trim() == "6");
            if interface.disable || !six {
                continue;
            }
            let Some(phy) = self.phy_of(&interface.device) else { continue };
            if self.radio_has_6ghz(&phy) {
                return Ok(Some(interface.device));
            }
        }
        Ok(None)
    }

    /// Whether any interface `pineapd` runs sits on a radio, and the first of those that is
    /// enabled, on any band.
    fn hops_any(&mut self) -> Result<(bool, Option<String>), Failure> {
        let interfaces: Vec<Interface> = fetch(&mut self.daemon, INTERFACES)?;
        let mut on_a_radio = false;
        for interface in interfaces {
            if self.phy_of(&interface.device).is_none() {
                continue;
            }
            on_a_radio = true;
            if !interface.disable {
                return Ok((true, Some(interface.device)));
            }
        }
        Ok((on_a_radio, None))
    }

    /// The radio the interface `device` sits on, from sysfs, or `None` when it is not there.
    fn phy_of(&self, device: &str) -> Option<String> {
        if !plain_name(device) {
            return None;
        }
        let name = self.sysfs.join("class/net").join(device).join("phy80211/name");
        let phy = fs::read_to_string(name).ok()?;
        Some(phy.trim().to_owned())
    }

    /// Whether any radio on the host lists a 6 GHz channel.
    fn any_radio_has_6ghz(&mut self) -> bool {
        let Ok(entries) = fs::read_dir(self.sysfs.join("class/ieee80211")) else {
            return false;
        };
        let phys: Vec<String> =
            entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect();
        phys.iter().any(|phy| self.radio_has_6ghz(phy))
    }

    /// Whether `phy` lists a 6 GHz channel, read through `iw` the first time it is asked.
    fn radio_has_6ghz(&mut self, phy: &str) -> bool {
        if let Some(&has) = self.phys.get(phy) {
            return has;
        }
        if !plain_name(phy) {
            return false;
        }
        // Only a read is kept: `iw` that fails or runs out of time is asked again at the next
        // check, so one slow start never leaves the source `Absent` for the capture.
        let has = match self.shell.output(&["iw", "phy", phy, "channels"]) {
            Ok(Some(text)) => lists_6ghz(&text),
            Ok(None) => {
                tracing::info!(phy, "iw did not list the radio's channels");
                return false;
            }
            Err(error) => {
                tracing::info!(phy, %error, "iw did not run");
                return false;
            }
        };
        tracing::info!(phy, six_ghz = has, "the Pager's radio");
        self.phys.insert(phy.to_owned(), has);
        has
    }
}

/// Whether `name` is a plain file name, safe to join under sysfs or pass to `iw`.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

/// The source running on a thread of its own, which ends as this is dropped.
#[derive(Debug)]
pub struct PagerWifi(Polling);

impl PagerWifi {
    /// Who the source is, for its feed, taking `bands`.
    #[must_use]
    pub fn info(bands: Bands) -> SourceInfo {
        let detail = match bands {
            Bands::All => "2.4 5 6 GHz",
            Bands::SixGhz => "6 GHz",
        };
        SourceInfo::new(PAGER_WIFI, SourceKind::Pager, SourceRadio::Wifi, "pineapd", detail)
    }

    /// The source on the Pager's own daemon and radios, as `mode` asks, or `None` when it is off.
    #[must_use]
    pub fn start(mode: PagerWifiMode) -> Option<Self> {
        let bands = Bands::of(mode)?;
        let limits = Limits { output: IW_WITHIN, restart: IW_WITHIN };
        let feed = SightingFeed::new(Self::info(bands));
        Some(Self::spawn(bands, feed, Api::default(), System::within(limits)))
    }

    /// Run the source of `bands` into `feed`, reading `daemon` and running `iw` through `shell`, a
    /// step each [`POLL_EVERY`].
    #[must_use]
    pub fn spawn<D, S>(bands: Bands, feed: SightingFeed, daemon: D, shell: S) -> Self
    where
        D: Daemon + Send + 'static,
        S: Shell + Send + 'static,
    {
        let mut poller = Poller::new(bands, feed.clone(), daemon, shell, SYSFS);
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
