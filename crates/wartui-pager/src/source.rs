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
//! **The source only reads.** It sends `GET` requests, looks in sysfs and runs `iw` to list a
//! radio's channels, so no exit, a `SIGKILL` included, has anything of its own to give back.
//!
//! **It takes every band `pineapd` hears, in both modes of `[pager] wifi`**, as the phone's Wi-Fi
//! source does. The engine deduplicates each source on its own, so a network the fleet hears is
//! stored under both, once per window each. The modes ([`Bands`]) differ in what `pineapd` hops:
//!
//! - **All channels changes nothing on the Pager.** `pineapd` gives each channel 200 ms in a hop of
//!   95, so a 6 GHz channel comes round every 20 s.
//! - **Prefer 6 GHz holds `pineapd`'s 6 GHz radio to 6 GHz** for the capture's length, so a 6 GHz
//!   channel comes round in 12 s. That narrowing is the adapter helper's, which gives it back on
//!   every exit (`crate::adapter`), never the source's. `pineapd`'s other radio keeps hopping
//!   2.4 GHz, and its networks are taken too. 5 GHz is then heard only by an adapter the operator
//!   added.
//!
//! **A sighting is placed by its stamp, which is whole seconds** ([`recon`]), so its position is up
//! to a second's travel behind where it was heard. Read each second, an entry was 0 to 2 s old at the
//! read on the bench, well within what the feed takes (`wartui_core::source::MAX_AGE`).
//!
//! **What it says about itself** ([`SourceState`]) is the same in both modes: `Off` while the run
//! does not want it, `Absent` when no interface `pineapd` lists sits on a radio, and `RadioOff`
//! when none of those is enabled or [`FAILS_BEFORE_OFF`] polls in a row fail. `SixGhzOff` when none
//! of those enabled hops 6 GHz, and otherwise `Running`. 6 GHz is the main thing the Pager's Wi-Fi
//! adds, since the nodes hear only 2.4 and 5 GHz, so the operator is told and can turn that radio
//! on. The capture carries on with the radios it has.
//!
//! **An interface hops 6 GHz when its `bands` lists `6` and its radio lists a 6 GHz channel.**
//! `wlan0mon`'s `bands` lists `6` on a radio with no 6 GHz, so `bands` alone would hide a
//! `wlan1mon` turned off. `iw` lists each radio's channels once. An `iw` that fails or runs out of
//! time says nothing of the radio, so the source stays `Running` and asks again at the next check.
//!
//! **The interfaces are checked at the run's start and each [`CHECK_EVERY`].** `pineapd`
//! restarts for a capture's GPS and bands before the link opens, and the source polls only once the
//! session scans, so the restart costs no poll. One failure is still not enough, should a restart
//! run late.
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
use recon::{PAGE_SIZE, Page, Recon, SIX_GHZ_MHZ};

/// The source's row key. The fleet is 1, and the Pager's Bluetooth takes 3.
pub const PAGER_WIFI: SourceId = SourceId(2);

/// The kernel's sysfs, where the radios and the interfaces are listed.
pub const SYSFS: &str = "/sys";

/// The interfaces `pineapd` runs.
pub const INTERFACES: &str = "/api/pineap/interfaces/get";

/// The longest `iw` is waited for.
const IW_WITHIN: Duration = Duration::from_secs(2);

/// The bands a run's radios hop, which the source's row names ([`PagerWifi::info`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bands {
    /// 2.4, 5 and 6 GHz.
    All,
    /// 6 GHz on the radio that hears it, and 2.4 GHz on the Pager's other one.
    PreferSixGhz,
}

impl Bands {
    /// The bands of `mode`, or `None` when it takes nothing.
    #[must_use]
    pub const fn of(mode: PagerWifiMode) -> Option<Self> {
        match mode {
            PagerWifiMode::Off => None,
            PagerWifiMode::AllChannels => Some(Self::All),
            PagerWifiMode::PreferSixGhz => Some(Self::PreferSixGhz),
        }
    }
}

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
    /// No interface `pineapd` lists sits on a radio.
    absent: bool,
    /// An interface `pineapd` runs is enabled on a radio.
    hops: bool,
    /// The interface found hopping at the last check, for the log: `None` before one.
    hopping: Option<Option<String>>,
    /// An interface is enabled on a radio, and none that is hops 6 GHz.
    six_ghz_off: bool,
    /// Whether each radio lists a 6 GHz channel, once `iw` has said.
    phys: HashMap<String, bool>,
    failures: Failures,
}

impl<D, S> fmt::Debug for Poller<D, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Poller")
            .field("state", &self.reporter.state())
            .field("absent", &self.absent)
            .field("hops", &self.hops)
            .field("six_ghz_off", &self.six_ghz_off)
            .field("failures", &self.failures)
            .finish_non_exhaustive()
    }
}

impl<D: Daemon, S: Shell> Poller<D, S> {
    /// The rules for reading `daemon` into `feed`, running `iw` through `shell`, with the
    /// interfaces under `sysfs`.
    #[must_use]
    pub fn new(feed: SightingFeed, daemon: D, shell: S, sysfs: impl Into<PathBuf>) -> Self {
        let scanning = feed.scanning();
        Self {
            reporter: Reporter::new(feed.clone()),
            feed,
            scanning,
            daemon,
            shell,
            sysfs: sysfs.into(),
            was_scanning: false,
            recon: Recon::new(),
            checked_at: None,
            absent: false,
            hops: true,
            hopping: None,
            six_ghz_off: false,
            phys: HashMap::new(),
            failures: Failures::new(SourceRadio::Wifi),
        }
    }

    /// One step at `now`, whose wall clock is `now_ms`: read recon if the run wants it, and report
    /// the state at a change or once [`REPORT_EVERY`] has passed. Returns the state.
    pub fn step(&mut self, now: Instant, now_ms: i64) -> SourceState {
        let scanning = *self.scanning.borrow();
        let state = if scanning {
            if !self.was_scanning {
                self.recon = Recon::new();
                self.checked_at = None;
                self.failures.reset();
                self.hops = true;
                self.hopping = None;
                self.six_ghz_off = false;
            }
            self.scan(now, now_ms)
        } else {
            SourceState::Off
        };
        self.was_scanning = scanning;
        self.reporter.report(state, now);
        state
    }

    /// Check the interfaces when due, then poll.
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
        if !self.hops || self.failures.off() {
            SourceState::RadioOff
        } else if self.six_ghz_off {
            SourceState::SixGhzOff
        } else {
            SourceState::Running
        }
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

    /// Check the interfaces `pineapd` runs for an enabled one on a radio, and for one that hops
    /// 6 GHz, setting [`Self::absent`], [`Self::hops`] and [`Self::six_ghz_off`]. Logs what
    /// changed.
    fn check(&mut self) -> Result<(), Failure> {
        let interfaces: Vec<Interface> = fetch(&mut self.daemon, INTERFACES)?;
        let mut on_radios: Vec<(Interface, String)> = interfaces
            .into_iter()
            .filter_map(|interface| self.phy_of(&interface.device).map(|phy| (interface, phy)))
            .collect();
        self.absent = on_radios.is_empty();
        on_radios.retain(|(interface, _)| !interface.disable);
        let hopping = on_radios.first().map(|(interface, _)| interface.device.clone());
        if self.hopping.as_ref() != Some(&hopping) {
            match &hopping {
                Some(device) => tracing::info!(device, "pineapd hops"),
                None => tracing::info!("no interface pineapd runs hops"),
            }
        }
        self.hops = hopping.is_some();
        self.hopping = Some(hopping);
        let six_ghz_off = self.hops && !self.may_hop_6ghz(&on_radios);
        if self.six_ghz_off != six_ghz_off {
            tracing::info!(six_ghz_off, "pineapd's 6 GHz changed");
        }
        self.six_ghz_off = six_ghz_off;
        Ok(())
    }

    /// Whether any of `enabled`, each with its radio, hops 6 GHz, or may since `iw` did not say.
    fn may_hop_6ghz(&mut self, enabled: &[(Interface, String)]) -> bool {
        enabled.iter().any(|(interface, phy)| {
            interface.bands.split(',').any(|band| band.trim() == "6")
                && self.radio_has_6ghz(phy) != Some(false)
        })
    }

    /// The radio the interface `device` sits on, from sysfs, or `None` when it is on none.
    fn phy_of(&self, device: &str) -> Option<String> {
        if !plain_name(device) {
            return None;
        }
        let name = self.sysfs.join("class/net").join(device).join("phy80211/name");
        let phy = fs::read_to_string(name).ok()?;
        Some(phy.trim().to_owned())
    }

    /// Whether `phy` lists a 6 GHz channel, or `None` when `iw` did not say. Only an answer is
    /// kept, so one slow start never settles it for the capture.
    fn radio_has_6ghz(&mut self, phy: &str) -> Option<bool> {
        if let Some(&has) = self.phys.get(phy) {
            return Some(has);
        }
        if !plain_name(phy) {
            return None;
        }
        let has = match self.shell.output(&["iw", "phy", phy, "channels"]) {
            Ok(Some(text)) => lists_6ghz(&text),
            Ok(None) => {
                tracing::info!(phy, "iw did not list the radio's channels");
                return None;
            }
            Err(error) => {
                tracing::info!(phy, %error, "iw did not run");
                return None;
            }
        };
        tracing::info!(phy, six_ghz = has, "the Pager's radio");
        self.phys.insert(phy.to_owned(), has);
        Some(has)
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
    /// Who the source is, for its feed, while its radios hop `bands`.
    #[must_use]
    pub fn info(bands: Bands) -> SourceInfo {
        let detail = match bands {
            Bands::All => "2.4 5 6 GHz",
            Bands::PreferSixGhz => "2.4 6 GHz",
        };
        SourceInfo::new(PAGER_WIFI, SourceKind::Pager, SourceRadio::Wifi, "pineapd", detail)
    }

    /// The source on the Pager's own daemon and radios, as `mode` asks, or `None` when it is off.
    #[must_use]
    pub fn start(mode: PagerWifiMode) -> Option<Self> {
        let feed = SightingFeed::new(Self::info(Bands::of(mode)?));
        let limits = Limits { output: IW_WITHIN, restart: IW_WITHIN };
        Some(Self::spawn(feed, Api::default(), System::within(limits)))
    }

    /// Run the source into `feed`, reading `daemon` and running `iw` through `shell`, a step each
    /// [`POLL_EVERY`].
    #[must_use]
    pub fn spawn<D, S>(feed: SightingFeed, daemon: D, shell: S) -> Self
    where
        D: Daemon + Send + 'static,
        S: Shell + Send + 'static,
    {
        let mut poller = Poller::new(feed.clone(), daemon, shell, SYSFS);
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
