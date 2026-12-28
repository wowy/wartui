//! Typed sightings from a receiver on the host: a phone's radios, the Pager's, or the simulator's.
//!
//! A source pushes what it hears into a [`SightingFeed`], and `runtime::drive` drains each feed
//! into the engine as an [`Event::Source`](crate::engine::Event::Source). Nothing here reaches the
//! store: the engine orders a sighting against the run, drops an excluded SSID, deduplicates and
//! places it. `docs/sources.md` is the design; § "The feed" has the reasoning in full.
//!
//! **A push never blocks.** A platform delivers results on a thread of its own choosing, and a
//! stalled one stalls its scanner. The feed is bounded ([`FEED_CAPACITY`]), and a push that finds
//! it full drops the sighting and counts it.
//!
//! **A sighting carries the time it was heard**, on the host's clock, since a platform redelivers
//! cached results. That time gates the feed's age limit and nothing else: the engine refuses one
//! older than the limit when it takes it, so the wait in the feed counts, and stores the moment it
//! took it. The feed refuses an old one at the push too, which only saves the queue.
//!
//! **A source says what it is doing** ([`SourceState`]), at each change and at least every
//! [`REPORT_EVERY`]. The runtime takes one that has said nothing for [`SILENT_AFTER`] as
//! [`SourceState::Silent`]: an adapter whose thread died says nothing.
//!
//! **A source runs while the run wants it** ([`SightingFeed::scanning`]): the runtime sets the flag
//! after each event from what the engine says.
//!
//! The feed names no platform type, no `rusqlite` and no `async` beyond tokio's `watch`, so it
//! compiles for a phone and tests against an invented clock, as [`crate::feed::FixFeed`] does.

pub mod sim;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use wartui_proto::bus::Security;
use wartui_proto::mac::Mac;

use crate::cell::{CellId, OperatorName};
use crate::record::{SourceId, SourceKind, SourceRadio};

/// How many sightings a feed holds before a push drops one.
///
/// A judgment, not a measurement: a few platform scans' worth. The runtime drains every feed four
/// times a second, so a feed fills only behind a stalled engine.
pub const FEED_CAPACITY: usize = 1024;

/// The oldest a sighting may be when the engine takes it, unless a bench widened the feed's limit
/// ([`SourceInfo::with_max_age`]).
///
/// A sighting is placed where the host is when the engine takes it, so its age is its position
/// error: 5 s is about 150 m at highway speed.
pub const DEFAULT_MAX_AGE: Duration = Duration::from_secs(5);

/// The longest an adapter goes without reporting its state ([`SightingFeed::report`]).
///
/// Often enough that a source is known to be alive well within [`SILENT_AFTER`].
pub const REPORT_EVERY: Duration = Duration::from_secs(10);

/// How long a source may say nothing before the runtime reports it [`SourceState::Silent`].
///
/// Three missed reports.
pub const SILENT_AFTER: Duration = Duration::from_secs(30);

/// One thing a source heard. Its `Debug` names no cell and no operator ([`crate::cell`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sighting {
    /// An access point.
    Wifi {
        /// When it was heard, in Unix milliseconds on the host's clock.
        heard_at_ms: i64,
        /// Its BSSID.
        bssid: Mac,
        /// Its SSID's bytes, empty when hidden.
        ssid: Vec<u8>,
        /// Its security, in the node's `AuthMode` vocabulary. A mode the vocabulary lacks is
        /// [`Security::Undefined`], as the node gives OWE.
        security: Security,
        /// The channel number within its band.
        channel: u16,
        /// The center frequency it was heard on, in MHz, which names the band.
        freq_mhz: u16,
        /// Its signal strength, in dBm.
        rssi: i16,
        /// The roaming consortium element's body, verbatim, when it sent one.
        rcoi: Option<Vec<u8>>,
    },
    /// A Bluetooth advertiser.
    Bluetooth {
        /// When it was heard, in Unix milliseconds on the host's clock.
        heard_at_ms: i64,
        /// Its address.
        address: Mac,
        /// The name it advertised, empty when it sent none.
        name: Vec<u8>,
        /// Its signal strength, in dBm.
        rssi: i16,
        /// The Bluetooth SIG company identifier from its manufacturer data, when it sent one.
        mfgr_id: Option<u16>,
    },
    /// A cell tower. An adapter drops a cell with no full identity, or no signal reading, before
    /// it gets here ([`CellId::new`]).
    Cell {
        /// When it was heard, in Unix milliseconds on the host's clock.
        heard_at_ms: i64,
        /// Which cell it is.
        cell: CellId,
        /// Its channel number, the ARFCN, UARFCN, EARFCN or NRARFCN, when known.
        arfcn: Option<u32>,
        /// Its operator's name, when known.
        operator: Option<OperatorName>,
        /// Its signal strength, in dBm. Each technology measures its own.
        dbm: i16,
    },
}

impl Sighting {
    /// When it was heard, in Unix milliseconds.
    #[must_use]
    pub const fn heard_at_ms(&self) -> i64 {
        match self {
            Self::Wifi { heard_at_ms, .. }
            | Self::Bluetooth { heard_at_ms, .. }
            | Self::Cell { heard_at_ms, .. } => *heard_at_ms,
        }
    }
}

/// Who a source is, for its `source` row and its age limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    /// Its row's key. The fleet is 1, and a front end numbers its sources from 2.
    pub id: SourceId,
    /// Who it is.
    pub kind: SourceKind,
    /// What it hears with.
    pub radio: SourceRadio,
    /// What it calls itself, such as the interface or the phone's model.
    pub name: String,
    /// What it reported it can do, as text, such as its bands.
    pub capabilities: String,
    /// The oldest a sighting may be when the engine takes it ([`DEFAULT_MAX_AGE`]).
    pub max_age: Duration,
}

impl SourceInfo {
    /// A source with the default age limit.
    #[must_use]
    pub fn new(
        id: SourceId,
        kind: SourceKind,
        radio: SourceRadio,
        name: impl Into<String>,
        capabilities: impl Into<String>,
    ) -> Self {
        Self {
            id,
            kind,
            radio,
            name: name.into(),
            capabilities: capabilities.into(),
            max_age: DEFAULT_MAX_AGE,
        }
    }

    /// Use `max_age` as the age limit. Widen it only on a bench's figures: a platform that
    /// delivers a whole scan at its end stamps the first channel seconds before the last.
    #[must_use]
    pub fn with_max_age(self, max_age: Duration) -> Self {
        Self { max_age, ..self }
    }
}

/// What a source says it is doing (`docs/sources.md` § "What a source says about itself").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    /// The operator has not turned it on, or the run does not want it.
    Off,
    /// It is delivering sightings.
    Running,
    /// It is delivering sightings, and nothing it reads hears 6 GHz, which it is there to add.
    SixGhzOff,
    /// The platform is holding it back, as Android does a Wi-Fi scan asked for too often.
    Waiting,
    /// The radio, or a service its scan needs, is switched off, or its scan fails to start.
    RadioOff,
    /// The platform denied it, as with a permission not granted.
    Refused,
    /// The host has no such radio.
    Absent,
    /// It has said nothing for [`SILENT_AFTER`]. Only the runtime gives this: an adapter reports
    /// one of the others.
    Silent,
}

/// What [`SightingFeed::push`] did with a sighting.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pushed {
    /// Queued for the engine.
    Taken,
    /// The feed was full, so it was dropped and counted.
    Full,
    /// Older than the feed's limit already, so it was refused and counted.
    Stale,
}

/// What the runtime takes from a feed at each drain ([`SightingFeed::drain`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drained {
    /// The sightings queued since the last drain, oldest first.
    pub sightings: Vec<Sighting>,
    /// Sightings dropped on a full feed, since it was made.
    pub dropped: u64,
    /// Sightings refused as stale at the push, since it was made.
    pub refused: u64,
    /// The state the source last reported.
    pub state: SourceState,
    /// How many reports it has made, so the runtime tells a fresh report from none.
    pub reports: u64,
}

#[derive(Debug)]
struct Inner {
    info: SourceInfo,
    queue: VecDeque<Sighting>,
    dropped: u64,
    refused: u64,
    state: SourceState,
    reports: u64,
}

/// A handle on one source's sightings, cheap to clone and safe to share between the adapter and
/// the runtime.
#[derive(Debug, Clone)]
pub struct SightingFeed {
    inner: Arc<Mutex<Inner>>,
    scanning: watch::Sender<bool>,
}

impl SightingFeed {
    /// An empty feed for `info`'s source, which starts [`SourceState::Off`] and not scanning.
    #[must_use]
    pub fn new(info: SourceInfo) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                info,
                queue: VecDeque::new(),
                dropped: 0,
                refused: 0,
                state: SourceState::Off,
                reports: 0,
            })),
            scanning: watch::Sender::new(false),
        }
    }

    /// Who the source is.
    #[must_use]
    pub fn info(&self) -> SourceInfo {
        self.lock().info.clone()
    }

    /// The source's row key.
    #[must_use]
    pub fn id(&self) -> SourceId {
        self.lock().info.id
    }

    /// Offer one sighting, as of `now_ms` on the host's clock. Never blocks.
    pub fn push(&self, sighting: Sighting, now_ms: i64) -> Pushed {
        let mut inner = self.lock();
        if is_stale(&sighting, now_ms, inner.info.max_age) {
            inner.refused += 1;
            return Pushed::Stale;
        }
        if inner.queue.len() >= FEED_CAPACITY {
            inner.dropped += 1;
            return Pushed::Full;
        }
        inner.queue.push_back(sighting);
        Pushed::Taken
    }

    /// Report what the source is doing. The adapter calls this at each change and at least every
    /// [`REPORT_EVERY`]; a source silent for [`SILENT_AFTER`] is taken as stopped.
    pub fn report(&self, state: SourceState) {
        let mut inner = self.lock();
        inner.state = state;
        inner.reports += 1;
    }

    /// Whether the run wants the source scanning. The adapter starts and stops its scan by it.
    #[must_use]
    pub fn scanning(&self) -> watch::Receiver<bool> {
        self.scanning.subscribe()
    }

    /// Tell the adapter whether to scan. The runtime calls this from what the engine says.
    pub fn set_scanning(&self, on: bool) {
        self.scanning.send_if_modified(|now| std::mem::replace(now, on) != on);
    }

    /// Take the queued sightings, with the feed's running totals and the source's last report.
    #[must_use]
    pub fn drain(&self) -> Drained {
        let mut inner = self.lock();
        Drained {
            sightings: inner.queue.drain(..).collect(),
            dropped: inner.dropped,
            refused: inner.refused,
            state: inner.state,
            reports: inner.reports,
        }
    }

    /// A poisoned mutex means a previous holder panicked mid-update; what it left is still
    /// readable and better than taking the capture down over one source.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether `sighting` is older than `max_age` at `now_ms`. One stamped ahead of the clock is taken
/// as heard then.
#[must_use]
pub fn is_stale(sighting: &Sighting, now_ms: i64, max_age: Duration) -> bool {
    let age_ms = now_ms.saturating_sub(sighting.heard_at_ms()).max(0);
    u128::from(age_ms.unsigned_abs()) > max_age.as_millis()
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
