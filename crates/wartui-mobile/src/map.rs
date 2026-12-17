//! The Map tab: the trail of one capture, colored by the networks heard along it, and the phone's
//! position on it.
//!
//! **What it shows.** While a scan runs, that capture's trail, growing. With none running, the
//! newest capture this build can read. A Captures row's Map action pins that capture until another
//! is shown or a scan starts. The model calls the map pinned only while the capture shown is not the
//! default, since a return to the default would change nothing. A shown capture that leaves the directory returns the map to the
//! default; the app core checks when the map becomes visible, on a Captures refresh and after a
//! delete.
//!
//! **The follower** ([`follow`]) is one task that owns a [`TrailBuilder`] for the capture shown,
//! and opens a read-only connection to it for each read, closed when the read ends. A connection
//! held between reads would still be open when the capture's writer closes at a stop, and SQLite
//! folds the WAL into the file only on the last connection's close. `app` spawns it, beside its
//! own task, so a long read never holds up an intent. It reads only while the map is visible, and
//! on resume reads from the builder's last row id, so nothing is recounted. The running capture is
//! read every [`READ_EVERY`], on the blocking pool, and nothing is held between reads, so the
//! writer's checkpoints can rewind the WAL. A saved capture is read once. When the scan stops, the
//! same trail is read once more and stands as saved, so a trail built live equals the trail read
//! from the finished file.
//!
//! **A capture that will not open is unreadable, and tried again.** A first read that fails keeps
//! none of its rows, so the trail never shows part of a capture the model calls unreadable. The
//! running capture is tried again at each tick and at the stop, and a saved one each time the map
//! is shown again: a passing error must not hide a whole drive. A new epoch publishes its empty trail at once, and a read still under way for
//! the old one is dropped.
//!
//! **The trail is its own stream**, [`App::next_trail`](crate::App::next_trail), not part of the
//! model: a model published four times a second must not carry two thousand segments.
//!
//! - There is always a current epoch, 1 or more. It moves whenever [`MapModel::capture`] changes,
//!   to `None` included, and [`MapModel::epoch`] carries it, since the model and the trail arrive
//!   on separate streams.
//! - `rev` moves on every change to the current trail: a segment closing, and the open segment
//!   growing, moving or closing. Sequence numbers alone cannot say the open segment moved, and a
//!   saved trail keeps an open tail forever, so the caller says what it has seen.
//! - The caller holds the last delta's `epoch` and `rev` and the last closed `seq`, and passes all
//!   three. Another epoch resolves at once with a reset and the whole trail; the current one waits
//!   for another `rev`, then gives the closed segments past `seq` and the open one. Nothing is held
//!   per caller, so two readers, or one that restarts, each stay right.
//!
//! **`here`** is the position the watch or the capture places rows at, so the dot moves with no
//! scan running. With no device, it is the phone's latest fix, only while the feed holds a fix run:
//! `FixFeed::latest` keeps the last fix however old.
//!
//! **The WDGWars territory overlay** ([`territory`]) rides the model as [`TerritoryModel`]: its
//! state, worded, how old the view's data is, and a revision that moves on each commit. It asks
//! the site only while the map is visible, the overlay on, a key set and the camera close enough;
//! it waits for the camera to rest, runs one fetch at a time on `app`'s job channel, and holds
//! automatic requests after a failure or a CANCEL. A front end reads the cells for its view with
//! [`App::territory_cells`](crate::App::territory_cells), outside the task, so a long read never
//! holds up an intent. A tap ([`MapIntent::Tap`]) is read on `app`'s job channel, and the model
//! carries the selected cell, worded. KEEP FOR OFFLINE ([`MapIntent::KeepOffline`]) fetches the
//! territories around `here` in the same slot, whatever the map shows, and the model carries its
//! radii, progress, how it ended and what the phone holds. The model wants the phone's location
//! while the box is on screen ([`MapIntent::KeepShown`]), since with no device `here` is the
//! phone's fix. `territory`'s `//!` gives each rule's reason.
//!
//! **Keeping the streets for offline use** ([`streets`]) rides the model as [`StreetsKeepModel`],
//! apart from the territories: the core plans the box and the zooms within OpenFreeMap's limits,
//! and the phone runs MapLibre's download from the order the model carries, reporting its progress
//! and its end as intents. It shares only the wait for a position with the territories' keep
//! ([`locate`]). `streets`' `//!` gives each rule's reason.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinError;
use tokio::time::MissedTickBehavior;
use wartui_app::capture::{CaptureRow, Uploads};
use wartui_app::view::PositionView;
use wartui_core::feed::FixFeed;
use wartui_core::store;
use wartui_core::trail::{self, Heat, TrailBuilder, TrailRules, TrailSegment};

use crate::model::{TextLine, Tone};
use crate::wording::captures::{capture_date, file_name};
use crate::wording::map as words;

pub(crate) mod locate;
pub(crate) mod streets;
pub(crate) mod territory;

pub use streets::{
    STREETS_BYTE_CAP, STREETS_PARALLEL, STREETS_TILE_CAP, STREETS_TOP_ZOOM, StreetsChoice,
    StreetsEnd, StreetsFault, StreetsHeld, StreetsKeepModel, StreetsOrder, StreetsPlan,
};
pub use territory::{
    CELL_CAP, DRAW_ZOOM, GridStep, KeepChoice, KeepProgress, KeepRadius, MERGE_ZOOM, MapBounds,
    MapCamera, MapPoint, RefreshAge, SelectedCell, StoredTile, TAP_ZOOM, TerritoryBand,
    TerritoryCells, TerritoryModel, TerritoryPrefs, TerritoryState, TerritoryView, band,
};

/// How often the running capture's trail is read while the map is visible.
pub const READ_EVERY: Duration = Duration::from_secs(2);

/// The epoch before any capture is shown.
pub(crate) const FIRST_EPOCH: u32 = 1;

/// What the Map tab shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MapModel {
    /// The trail this model describes: [`TrailDelta::epoch`].
    pub epoch: u32,
    /// The file name of the capture shown.
    pub capture: Option<String>,
    /// `running`, or when the capture started: `2026-12-06 09:14`.
    pub title: Option<TextLine>,
    /// A `Show` naming a capture picked it, and it is not the default capture now; false when the
    /// capture shown is the default.
    pub pinned: bool,
    /// The default capture, the one [`MapIntent::Show`] with `None` returns to, is the capture
    /// running.
    pub default_live: bool,
    /// The position now.
    pub here: Option<Here>,
    /// Distinct Wi-Fi networks the trail has placed, estimated. The phone draws the `~`.
    pub total_aps: u64,
    /// Five steps, [`Heat::Zero`] first.
    pub legend: Vec<HeatStep>,
    /// Where the trail stands.
    pub state: TrailState,
    /// The WDGWars territory overlay.
    pub territory: TerritoryModel,
    /// Keeping the streets for offline use.
    pub streets: StreetsKeepModel,
}

/// Where the phone is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Here {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
    /// The fix's reported horizontal accuracy, in meters, when its source gives one.
    pub accuracy_m: Option<f64>,
}

/// One step of the heat legend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeatStep {
    /// The bucket.
    pub heat: Heat,
    /// The networks a segment heard to fall in it: `1-9`, `80+`.
    pub label: String,
}

/// Where the trail shown stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrailState {
    /// Nothing to draw, and why.
    Empty(EmptyWhy),
    /// The capture's first read has not ended, or the map has not been visible since it was shown.
    Loading,
    /// The running capture, positioned or not yet.
    Live,
    /// A finished capture with a positioned Wi-Fi row.
    Saved,
}

/// Why the map has no trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyWhy {
    /// The directory holds no capture this build can read.
    NoCapture,
    /// The saved capture has no positioned Wi-Fi row. The trail skips Bluetooth.
    NoPositionedRow,
    /// The capture could not be opened: another build's schema, or a file damaged or changed since
    /// it was listed.
    Unreadable,
}

/// What the Map tab asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum MapIntent {
    /// The map is on screen, or not. The trail is read, and territories asked for, only while it
    /// is.
    Visible(bool),
    /// The keep-for-offline box is on screen, or not. The core wants the phone's location while it
    /// is, so REFRESH has a position to center on.
    KeepShown(bool),
    /// Show the capture with this file name, or with `None` return to the default.
    Show { capture: Option<String> },
    /// The territory overlay's preferences, which the phone keeps: sent at start and on each
    /// change.
    Territories(TerritoryPrefs),
    /// The camera came to rest.
    Camera(MapCamera),
    /// End a running territory fetch.
    CancelTerritories,
    /// The operator tapped the map here: select the held cell there, or clear the selection.
    Tap(MapPoint),
    /// KEEP FOR OFFLINE: fetch the territories within this radius of the phone's position, `here`,
    /// whatever the map shows.
    KeepOffline(KeepRadius),
    /// End KEEP FOR OFFLINE. What it stored stays.
    CancelKeepOffline,
    /// The phone's switch for the streets on the map: sent at start and on each change. Off ends a
    /// streets keep.
    Streets(bool),
    /// Keep the streets within this radius of the phone's position, `here`, for offline use.
    KeepStreets(KeepRadius),
    /// End keeping the streets: the order leaves the model.
    CancelKeepStreets,
    /// The streets' keep is on screen, or not. The core wants the phone's location while it is,
    /// so a keep has a position to center on.
    StreetsKeepShown(bool),
    /// The phone's download of order `id` has kept `tiles` tiles and `bytes` bytes.
    StreetsProgress {
        /// The order's id.
        id: u64,
        /// The tiles kept.
        tiles: u32,
        /// The bytes kept.
        bytes: u64,
    },
    /// The phone's download of order `id` ended.
    StreetsEnded {
        /// The order's id.
        id: u64,
        /// How it ended.
        end: StreetsEnd,
    },
    /// What the phone holds of the streets kept: `None` for nothing.
    StreetsHeld(Option<StreetsHeld>),
}

/// What changed in the trail since the caller's last delta.
#[derive(Debug, Clone, PartialEq)]
pub struct TrailDelta {
    /// Which trail this is. It moves when the capture shown changes.
    pub epoch: u32,
    /// Moves on every change to this trail.
    pub rev: u64,
    /// Drop what was drawn: `closed` starts at seq 1.
    pub reset: bool,
    /// The closed segments past the caller's, in order.
    pub closed: Vec<TrailSegment>,
    /// The stretch still being driven. Replace the one drawn; do not append it.
    pub open: Option<TrailSegment>,
}

/// What the app core asks the follower to read. The latest wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Follow {
    /// The trail's epoch.
    pub epoch: u32,
    /// The capture shown.
    pub capture: Option<PathBuf>,
    /// It is the capture running.
    pub live: bool,
    /// The map is on screen.
    pub visible: bool,
    /// How many times the map has come on screen. A count, not an edge: the channel keeps only
    /// the latest, so a hide and a show between two looks would be lost.
    pub shows: u32,
}

impl Follow {
    /// Nothing shown, and the map hidden.
    pub(crate) const fn first() -> Self {
        Self { epoch: FIRST_EPOCH, capture: None, live: false, visible: false, shows: 0 }
    }
}

/// What a read came to, for the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It read: the networks placed, estimated, and whether any Wi-Fi row was positioned.
    Read { total_aps: u64, positioned: bool },
    /// The capture could not be opened or read.
    Unreadable,
}

/// The follower's word on a trail, sent when what the model shows of it changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Report {
    /// The trail it is about.
    pub epoch: u32,
    /// What its last read came to.
    pub outcome: Outcome,
}

/// The trail as published. `closed` is shared, and rebuilt only when a segment closes.
#[derive(Debug, Clone)]
pub(crate) struct Trail {
    epoch: u32,
    rev: u64,
    closed: Arc<Vec<TrailSegment>>,
    open: Option<TrailSegment>,
}

impl Trail {
    /// No segment, at `epoch`.
    pub(crate) fn empty(epoch: u32, rev: u64) -> Self {
        Self { epoch, rev, closed: Arc::default(), open: None }
    }

    /// What a caller holding `epoch`, `after_seq` and `rev` is owed, or `None` while it holds the
    /// current trail.
    pub(crate) fn owed(&self, epoch: u32, after_seq: u32, rev: u64) -> Option<TrailDelta> {
        if epoch != self.epoch {
            Some(self.delta(true, 0))
        } else if rev != self.rev {
            Some(self.delta(false, after_seq))
        } else {
            None
        }
    }

    /// The closed segments past `after_seq`, and the open one. Segments are numbered from 1 with
    /// no gap, so segment `n` is at index `n - 1`.
    fn delta(&self, reset: bool, after_seq: u32) -> TrailDelta {
        let from = usize::try_from(after_seq).unwrap_or(usize::MAX);
        TrailDelta {
            epoch: self.epoch,
            rev: self.rev,
            reset,
            closed: self.closed.get(from..).map(<[_]>::to_vec).unwrap_or_default(),
            open: self.open.clone(),
        }
    }
}

/// The Map tab's model.
///
/// `shown` is the capture shown, `pinned` whether a pin holds it and it is not the default, and
/// `live` whether it is the one running; `default_live` whether
/// any capture runs; `read` is the follower's last word on this epoch, and `loaded` whether a read
/// of the captures directory has ended. `territory` is the overlay's model, and `streets` the
/// streets keep's.
// Each is a separate fact the app core holds; a struct to hold them would only rename them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn model(
    epoch: u32,
    shown: Option<&Path>,
    pinned: bool,
    live: bool,
    default_live: bool,
    read: Option<Outcome>,
    loaded: bool,
    here: Option<Here>,
    territory: TerritoryModel,
    streets: StreetsKeepModel,
) -> MapModel {
    let state = match (shown, read) {
        // No flash of "no captures" before the directory has been read.
        (None, _) if !loaded => TrailState::Loading,
        (None, _) => TrailState::Empty(EmptyWhy::NoCapture),
        (Some(_), None) => TrailState::Loading,
        (Some(_), Some(Outcome::Unreadable)) => TrailState::Empty(EmptyWhy::Unreadable),
        (Some(_), Some(Outcome::Read { .. })) if live => TrailState::Live,
        (Some(_), Some(Outcome::Read { positioned: true, .. })) => TrailState::Saved,
        (Some(_), Some(Outcome::Read { positioned: false, .. })) => {
            TrailState::Empty(EmptyWhy::NoPositionedRow)
        }
    };
    let total_aps = match read {
        Some(Outcome::Read { total_aps, .. }) => total_aps,
        Some(Outcome::Unreadable) | None => 0,
    };
    let title = shown.map(|path| {
        if live {
            TextLine::new(words::RUNNING, Tone::Ok)
        } else {
            TextLine::new(capture_date(path), Tone::Text)
        }
    });
    MapModel {
        epoch,
        capture: shown.map(file_name),
        title,
        pinned: pinned && shown.is_some(),
        default_live,
        here,
        total_aps,
        legend: legend(&TrailRules::default()),
        state,
        territory,
        streets,
    }
}

/// The legend's five steps under `rules`: `Zero` from 0, then each bound to the next.
fn legend(rules: &TrailRules) -> Vec<HeatStep> {
    let [few, several, many, dense] = trail::legend(rules);
    let steps = [
        (Heat::Zero, 0),
        (Heat::Few, few),
        (Heat::Several, several),
        (Heat::Many, many),
        (Heat::Dense, dense),
    ];
    steps
        .iter()
        .enumerate()
        .map(|(i, &(heat, from))| {
            let below = steps.get(i + 1).map(|&(_, next)| next);
            HeatStep { heat, label: words::heat_range(from, below) }
        })
        .collect()
}

/// Where the phone is: the position the watch or the capture places rows at, when one is held,
/// else the feed's latest fix while it holds a fix run as of `now_ms`.
pub(crate) fn here(
    position: Option<&PositionView>,
    feed: Option<&FixFeed>,
    now_ms: i64,
) -> Option<Here> {
    match position {
        Some(position) => {
            Some(Here { lat: position.lat?, lon: position.lon?, accuracy_m: position.accuracy_m })
        }
        None => {
            let feed = feed?;
            feed.fix_run(now_ms)?;
            let fix = feed.latest()?;
            Some(Here { lat: fix.lat?, lon: fix.lon?, accuracy_m: fix.accuracy })
        }
    }
}

/// The capture the map shows when none is pinned: the one `running`, else the newest of `rows`
/// (newest first) this build can read and that `exists`, so a list read before a delete is not
/// trusted.
pub(crate) fn default_capture(
    running: Option<&Path>,
    rows: &[CaptureRow],
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(running) = running {
        return Some(running.to_path_buf());
    }
    rows.iter()
        .find(|row| row.uploads != Uploads::Unreadable && exists(&row.path))
        .map(|row| row.path.clone())
}

/// Follow the trail `asked` names, publishing it on `trail` and its outcome through `report`,
/// until `asked` closes. Dropping `trail` then ends every caller's wait.
pub(crate) async fn follow(
    mut asked: watch::Receiver<Follow>,
    trail: watch::Sender<Trail>,
    report: impl Fn(Report),
) {
    let (epoch, rev) = {
        let first = trail.borrow();
        (first.epoch, first.rev)
    };
    let mut follower = Follower::new(trail, epoch, rev);
    let mut ticks = tokio::time::interval(READ_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let want = asked.borrow_and_update().clone();
        follower.start(want.epoch);
        follower.shown(want.shows);
        if follower.wants_read(&want) {
            if !follower.read(&want, &mut asked, &report).await {
                return;
            }
            ticks.reset();
            continue;
        }
        let following = want.visible && want.live && want.capture.is_some();
        tokio::select! {
            changed = asked.changed() => if changed.is_err() {
                return;
            },
            _ = ticks.tick(), if following => follower.due = true,
        }
    }
}

/// The follower's state, for one epoch at a time.
struct Follower {
    trail: watch::Sender<Trail>,
    epoch: u32,
    /// The last `rev` published, across epochs.
    rev: u64,
    builder: TrailBuilder,
    /// A read of this epoch has ended.
    read: bool,
    /// A read of the capture saved has ended: nothing more is read.
    finished: bool,
    /// The capture could not be opened or first read, and has not been read whole since.
    unreadable: bool,
    /// [`Follow::shows`] at the last look.
    shows: u32,
    /// A tick came since the last read.
    due: bool,
    /// The last outcome reported for this epoch.
    reported: Option<Outcome>,
}

/// What one read on the blocking pool gives back.
struct Read {
    builder: TrailBuilder,
    failed: Option<String>,
}

impl Follower {
    fn new(trail: watch::Sender<Trail>, epoch: u32, rev: u64) -> Self {
        Self {
            trail,
            epoch,
            rev,
            builder: TrailBuilder::new(TrailRules::default()),
            read: false,
            finished: false,
            unreadable: false,
            shows: 0,
            due: false,
            reported: None,
        }
    }

    /// Note how many times the map has come on screen. Shown again, a saved capture that was unreadable is
    /// tried again.
    fn shown(&mut self, shows: u32) {
        if shows != self.shows && self.unreadable {
            self.finished = false;
        }
        self.shows = shows;
    }

    /// Follow `epoch`: when it is another, drop the trail and publish it empty at once.
    fn start(&mut self, epoch: u32) {
        if epoch == self.epoch {
            return;
        }
        self.epoch = epoch;
        self.builder = TrailBuilder::new(TrailRules::default());
        self.read = false;
        self.finished = false;
        self.unreadable = false;
        self.due = false;
        self.reported = None;
        self.rev += 1;
        self.trail.send_replace(Trail::empty(epoch, self.rev));
    }

    /// Whether `want` calls for a read now: the first, a tick's on the running capture, or the one
    /// a saved capture gets, the stop's included.
    fn wants_read(&self, want: &Follow) -> bool {
        want.capture.is_some()
            && want.visible
            && !self.finished
            && (!self.read || !want.live || self.due)
    }

    /// Read `want`'s capture on the blocking pool. A new epoch meanwhile drops the read's result.
    /// Returns `false` once `asked` closes.
    async fn read(
        &mut self,
        want: &Follow,
        asked: &mut watch::Receiver<Follow>,
        report: &impl Fn(Report),
    ) -> bool {
        let Some(path) = want.capture.clone() else { return true };
        self.due = false;
        let builder =
            std::mem::replace(&mut self.builder, TrailBuilder::new(TrailRules::default()));
        let live = want.live;
        let mut reading = tokio::task::spawn_blocking(move || read_trail(&path, builder));
        let joined = loop {
            tokio::select! {
                joined = &mut reading => break joined,
                changed = asked.changed() => {
                    if changed.is_err() {
                        return false;
                    }
                    let epoch = asked.borrow_and_update().epoch;
                    if epoch != self.epoch {
                        // The read ends on its own; its builder is the old epoch's.
                        self.start(epoch);
                        return true;
                    }
                }
            }
        };
        self.take(joined, live);
        self.publish();
        let outcome = self.outcome();
        // The read that finishes a capture is always reported: the app core forgets the live
        // outcome when the capture stops.
        if self.reported != Some(outcome) || self.finished {
            self.reported = Some(outcome);
            report(Report { epoch: self.epoch, outcome });
        }
        true
    }

    /// Take a read's result. An open or a first read that fails makes the capture unreadable; a
    /// later one keeps the trail, and the running capture is read again at the next tick.
    fn take(&mut self, joined: Result<Read, JoinError>, live: bool) {
        match joined {
            Ok(Read { builder, failed: None }) => {
                self.builder = builder;
                self.unreadable = false;
            }
            Ok(Read { builder, failed: Some(error) }) => {
                let first = !self.read || self.unreadable;
                tracing::warn!(error, first, "reading the trail");
                if first {
                    // Its rows are dropped: the next try starts from the first.
                    self.unreadable = true;
                } else {
                    self.builder = builder;
                }
            }
            Err(error) => {
                tracing::error!(%error, "reading the trail");
                self.unreadable = true;
            }
        }
        self.read = true;
        self.finished = !live;
    }

    /// Publish the trail when a segment closed or the open one changed.
    fn publish(&mut self) {
        let closed = self.builder.closed();
        let open = self.builder.open();
        let (closed_moved, open_moved) = {
            let shown = self.trail.borrow();
            (shown.closed.len() != closed.len(), shown.open != open)
        };
        if !closed_moved && !open_moved {
            return;
        }
        self.rev += 1;
        let rev = self.rev;
        self.trail.send_modify(|shown| {
            if closed_moved {
                shown.closed = Arc::new(closed.to_vec());
            }
            shown.open = open;
            shown.rev = rev;
        });
    }

    /// What the reads of this epoch came to.
    fn outcome(&self) -> Outcome {
        if self.unreadable {
            return Outcome::Unreadable;
        }
        let positioned = !self.builder.closed().is_empty() || self.builder.open().is_some();
        Outcome::Read { total_aps: self.builder.total_aps(), positioned }
    }
}

/// Read the capture at `path` into `builder`, through a connection opened for this read alone.
fn read_trail(path: &Path, mut builder: TrailBuilder) -> Read {
    let conn = match store::open_readonly(path) {
        Ok(conn) => conn,
        Err(error) => return Read { builder, failed: Some(error.to_string()) },
    };
    let failed = trail::read(&conn, &mut builder).err().map(|error| error.to_string());
    Read { builder, failed }
}

#[cfg(test)]
mod tests {
    use wartui_core::feed::{FeedLoss, LocationFix, Pushed};
    use wartui_core::position::DEFAULT_MAX_AGE;

    use super::*;

    /// A capture listed as `stamp`, readable or not.
    fn row(stamp: &str, readable: bool) -> CaptureRow {
        let path = PathBuf::from(format!("captures/wartui-{stamp}.db"));
        let started = wartui_app::capture::started(&path).expect("a dated name");
        let uploads = if readable {
            Uploads::Read { wdgwars: None, wigle: None, test_data: false }
        } else {
            Uploads::Unreadable
        };
        CaptureRow { path, bytes: 4096, started, uploads, exports: Vec::new() }
    }

    /// A feed holding a fix near 0° N 0° E, taken at `at_ms`.
    fn feed_with_fix(at_ms: i64) -> FixFeed {
        let feed = FixFeed::new(DEFAULT_MAX_AGE);
        let fix = LocationFix {
            lat: 0.0012,
            lon: 0.0034,
            alt_msl: None,
            accuracy_m: Some(4.0),
            at_ms,
            mock: false,
        };
        assert_eq!(feed.push(fix, at_ms), Pushed::Taken);
        feed
    }

    const NOW_MS: i64 = 1_777_642_477_000;

    /// The territory overlay's model, off.
    fn off() -> TerritoryModel {
        let units = crate::settings::Units::default();
        territory::Overlay::new(false).model(tokio::time::Instant::now(), 0, units)
    }

    /// The streets keep's model, idle.
    fn idle() -> StreetsKeepModel {
        streets::StreetsKeep::new().model(None, crate::settings::Units::default())
    }

    #[test]
    fn map_model_shows_newest_capture_when_idle() {
        let rows = [row("2026-12-06-09-14-00", true), row("2026-12-05-18-00-00", true)];

        let shown = default_capture(None, &rows, |_| true).expect("a capture");
        let read = Outcome::Read { total_aps: 42, positioned: true };
        let model =
            model(2, Some(&shown), false, false, false, Some(read), true, None, off(), idle());

        assert_eq!(model.capture.as_deref(), Some("wartui-2026-12-06-09-14-00.db"));
        assert_eq!(model.title, Some(TextLine::new("2026-12-06 09:14", Tone::Text)));
        assert_eq!(model.state, TrailState::Saved);
        assert!(!model.pinned);
        assert_eq!(model.total_aps, 42);
        let labels: Vec<&str> = model.legend.iter().map(|step| step.label.as_str()).collect();
        assert_eq!(labels, ["0", "1-9", "10-29", "30-79", "80+"]);
        assert_eq!(model.legend[0].heat, Heat::Zero);
        // A list read before the newest was deleted is not trusted.
        let newest = rows[0].path.clone();
        let rest = default_capture(None, &rows, |path| path != newest);
        assert_eq!(rest, Some(rows[1].path.clone()));
    }

    #[test]
    fn map_model_gives_here_when_phone_holds_a_fix() {
        let feed = feed_with_fix(NOW_MS);

        let here = here(None, Some(&feed), NOW_MS + 500);

        assert_eq!(here, Some(Here { lat: 0.0012, lon: 0.0034, accuracy_m: Some(4.0) }));
    }

    #[test]
    fn map_model_says_why_when_saved_capture_has_no_positioned_row() {
        let shown = PathBuf::from("captures/wartui-2026-12-06-09-14-00.db");
        let read = Outcome::Read { total_aps: 0, positioned: false };

        let model =
            model(3, Some(&shown), true, false, false, Some(read), true, None, off(), idle());

        assert_eq!(model.state, TrailState::Empty(EmptyWhy::NoPositionedRow));
        assert!(model.pinned);
    }

    #[test]
    fn map_model_reads_live_when_running_capture_has_no_positioned_row() {
        let shown = PathBuf::from("captures/wartui-2026-12-06-09-14-00.db");
        let read = Outcome::Read { total_aps: 0, positioned: false };

        let model =
            model(4, Some(&shown), false, true, true, Some(read), true, None, off(), idle());

        assert_eq!(model.state, TrailState::Live);
        assert_eq!(model.title, Some(TextLine::new("running", Tone::Ok)));
        // Before its first read ends, it loads.
        let loading =
            super::model(4, Some(&shown), false, true, true, None, true, None, off(), idle());
        assert_eq!(loading.state, TrailState::Loading);
    }

    #[test]
    fn map_model_gives_no_here_when_the_feed_holds_no_fix_run() {
        let feed = feed_with_fix(NOW_MS);

        // The fix is held, and a minute old: no run.
        assert!(feed.latest().is_some());
        assert_eq!(here(None, Some(&feed), NOW_MS + 60_000), None);
        // A loss ends the run at once.
        feed.lost(FeedLoss::Disabled);
        assert_eq!(here(None, Some(&feed), NOW_MS + 500), None);
        assert_eq!(here(None, None, NOW_MS), None);
    }
}
