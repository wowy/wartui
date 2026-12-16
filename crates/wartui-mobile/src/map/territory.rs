//! The WDGWars territory overlay's state: whether it is on, where the camera rests, when to ask
//! the site, what a fetch is doing and how fresh the view's data is.
//!
//! [`Overlay`] is pure: it takes tokio's clock for the debounce and the holds, and Unix seconds for
//! a tile's age, so a test on the paused clock decides both. `app` holds it, spawns the [`Ask`] it
//! returns, and hands back the [`Report`]. [`fetch`] is the job's body, on the blocking pool.
//!
//! **It asks only while the map is visible, the overlay on, a WDGWars key set and the camera at
//! [`MIN_ZOOM`] or closer.** Below it the site sends no cells. A change that breaks any of these
//! drops the pending plan; one that restores them plans at once, after any hold.
//!
//! **A camera plans once it has rested [`SETTLE`].** The phone reports the camera each time it
//! rests, so a run of short pans inside a second is one plan, for the last view.
//!
//! **One job at a time, and a pan never cancels it.** A plan reads the view's stored tiles and
//! asks `wartui_app::territory::next_request` for one region; the job fetches it and reads the
//! view again. After a commit the overlay plans again at once, so a view larger than one region,
//! or across the antimeridian, takes several requests in sequence. With nothing due it plans again
//! in [`REPLAN_EVERY`], as tiles age past the setting. A camera that moves during a job is planned
//! for when the job reports.
//!
//! **A job's reading of the view holds only for the tiles it was read for.** The state and the age
//! come from the last job's reading, tagged with the tiles covering its view. A camera over other
//! tiles reads as unknown, part missing and no age, until a job reads it; one that moves within the
//! same tiles keeps the reading, so the age does not flicker on each small pan.
//!
//! **A failure holds automatic requests for [`FAILED_HOLD`]**, so a site that is down is not asked
//! again on every pan, and says why until a commit, a key change or the overlay turned off.
//! REFRESH ignores the hold: the operator asked. CANCEL holds as a failure does, without a reason,
//! or the next plan would restart the fetch the operator just stopped. A canceled or failed fetch
//! commits nothing, so the stored data stays drawn.
//!
//! **A key change cancels the running job**, whose request carries the old key, and holds nothing.
//! A canceled job's failure, from CANCEL, the overlay turned off or a key change, reads as the
//! cancel: no reason and no hold of its own. The request may fail before the job reads its cancel,
//! and a 401 on the old key says nothing about the new one.
//!
//! **REFRESH applies to the view it was pressed for.** A camera over other tiles ends it, so the
//! next view plans with the setting, not [`MIN_REFETCH`]: a refresh at Never would otherwise fetch
//! what the setting forbids. During a live job REFRESH starts nothing. During a canceled one it
//! waits and runs as that job reports: the job ends only when it next reads its cancel, which may
//! be a connect or a response away, and the press would otherwise be lost.
//!
//! **The overlay asks from [`DRAW_ZOOM`], the boundary below which nothing is drawn.** It is
//! [`MIN_ZOOM`] now, below which the site sends no cells. If it is raised, nothing is fetched for a
//! view that would not be drawn. It is never below [`MIN_ZOOM`].
//!
//! **A cell is merged into a row run only where it cannot be told apart.** The overlay shows where
//! to drive to take one cell, so from [`MERGE_ZOOM`] in every record is one cell. Between
//! [`DRAW_ZOOM`] and [`MERGE_ZOOM`] adjacent cells of one gang are read as one run. Both are
//! published in [`TerritoryModel`], so Android and iOS draw the same bands. They are equal now,
//! so nothing is merged; a bench decides whether merging is needed and invisible, and moves the
//! boundaries (#700).
//!
//! **A front end reads the cells for its view itself** ([`read_view`], outside the task), and the
//! answer carries the revision read before it: a commit between the two can only make the tag
//! older than the data, which costs one more read when the newer revision arrives, never a stale
//! draw left standing. A read begun while the model shows the overlay off answers
//! [`TerritoryCells::Off`], not an empty view: the phone may read before the task publishes the
//! overlay turned on, and with every tile fresh no commit would move the revision to prompt a
//! second read. So a front end reads again when the revision moves past the tag, or when the
//! state leaves `Off`. Past [`CELL_CAP`] the answer is a refusal, never a part of the view.
//!
//! **The tapped cell is found by arithmetic on the point and one key read** ([`pick`], on the job
//! channel), not from what is drawn. Each tap takes the next pick number, so only the latest read
//! applies. A read tagged with an older revision is read again, and each commit reads the selected
//! cell again at its center, so a refresh that drops it clears it. Turning the overlay off clears
//! it.
//!
//! **The camera's bounds never reach a log.** They say where the operator is. [`MapCamera`]'s
//! `Debug` prints the zoom alone, [`MapBounds`]' and [`MapPoint`]'s print nothing of where they
//! are, an [`Ask`] and a [`Pick`] have no `Debug`, and the jobs log tile and cell counts.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::time::Instant;
use wartui_app::territory::{
    Client, FetchError, Fetched, MIN_REFETCH, MIN_ZOOM, due as tile_due, next_request,
};
use wartui_core::territory::{
    Bounds, CellsIn, Held, Reader, Region, Territories, TerritoryError, Tile, ViewIn,
};

use crate::model::{TextLine, Tone};
use crate::wording::map as words;

/// How long the camera rests before a plan.
pub const SETTLE: Duration = Duration::from_secs(1);

/// How often a view with nothing due is planned again while the overlay asks.
pub const REPLAN_EVERY: Duration = Duration::from_secs(60);

/// How long a failure, or CANCEL, holds automatic requests.
pub const FAILED_HOLD: Duration = Duration::from_secs(60);

/// The lowest zoom the overlay asks, reads and draws at. Never below [`MIN_ZOOM`].
pub const DRAW_ZOOM: f64 = MIN_ZOOM;

/// The zoom from which every cell is read alone. Below it, down to [`DRAW_ZOOM`], adjacent cells
/// of one gang in one row are read as one run.
pub const MERGE_ZOOM: f64 = DRAW_ZOOM;

/// The most cells one view's read returns. Past it the read refuses with
/// [`TerritoryCells::TooMany`].
pub const CELL_CAP: usize = 50_000;

/// What the overlay draws at a zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerritoryBand {
    /// Below [`DRAW_ZOOM`], or a zoom that is not finite: nothing is asked, read or drawn.
    Hidden,
    /// From [`DRAW_ZOOM`] to below [`MERGE_ZOOM`]: cells are read as row runs.
    Merged,
    /// [`MERGE_ZOOM`] or closer: every run is one cell.
    Cells,
}

/// The band `zoom` falls in.
#[must_use]
pub fn band(zoom: f64) -> TerritoryBand {
    band_between(zoom, DRAW_ZOOM, MERGE_ZOOM)
}

/// The band `zoom` falls in, between a draw boundary `draw` and a merge boundary `merge`.
fn band_between(zoom: f64, draw: f64, merge: f64) -> TerritoryBand {
    if !zoom.is_finite() || zoom < draw {
        TerritoryBand::Hidden
    } else if zoom < merge {
        TerritoryBand::Merged
    } else {
        TerritoryBand::Cells
    }
}

/// A map view's box, in degrees. Its `Debug` prints none of its edges: they say where the operator
/// looks.
#[derive(Clone, Copy, PartialEq)]
pub struct MapBounds {
    /// The south edge.
    pub south: f64,
    /// The west edge: east of `east` when the view crosses the antimeridian.
    pub west: f64,
    /// The north edge.
    pub north: f64,
    /// The east edge.
    pub east: f64,
}

impl fmt::Debug for MapBounds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapBounds").finish_non_exhaustive()
    }
}

/// A point on the map, in degrees. Its `Debug` prints neither coordinate.
#[derive(Clone, Copy, PartialEq)]
pub struct MapPoint {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
}

impl fmt::Debug for MapPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapPoint").finish_non_exhaustive()
    }
}

/// What a view's read of the stored territories found. Read again when the model's revision moves
/// past the tag, or when its territory state leaves [`TerritoryState::Off`].
#[derive(Debug, Clone, PartialEq)]
pub enum TerritoryCells {
    /// The cells and stored tiles in view.
    View(TerritoryView),
    /// The overlay was off when the read began: draw none, and read again once the model's
    /// territory state leaves [`TerritoryState::Off`].
    Off,
    /// More than [`CELL_CAP`] cells meet the view: draw none.
    TooMany {
        /// The revision the read was made at.
        revision: u64,
    },
}

/// The cells and stored tiles in a view, read at one revision.
#[derive(Debug, Clone, PartialEq)]
pub struct TerritoryView {
    /// The model's revision when the read began. The data may be newer, never older.
    pub revision: u64,
    /// The band the zoom falls in.
    pub band: TerritoryBand,
    /// A cell's size, or `None` when nothing is stored.
    pub step: Option<GridStep>,
    /// The held cells, as runs, south to north, then west to east.
    pub cells: Vec<CellRun>,
    /// The stored tiles that meet the view. A part of the view with none has no data, which is not
    /// the same as unheld.
    pub tiles: Vec<StoredTile>,
}

impl TerritoryView {
    /// A view with nothing in it, at `revision` and in `band`.
    pub(crate) fn empty(revision: u64, band: TerritoryBand) -> Self {
        Self { revision, band, step: None, cells: Vec::new(), tiles: Vec::new() }
    }
}

/// A cell's height and width, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridStep {
    /// Its height.
    pub lat: f64,
    /// Its width.
    pub lng: f64,
}

/// Held cells of one gang in one row, drawn as one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellRun {
    /// The first cell's south edge, in degrees.
    pub south: f64,
    /// The first cell's west edge, in degrees.
    pub west: f64,
    /// How many cells run east from the first.
    pub cells: u32,
    /// The gang's color, `0xRRGGBB`.
    pub color: u32,
}

/// A stored 1° tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredTile {
    /// Its south edge, in whole degrees.
    pub south: i32,
    /// Its west edge, in whole degrees.
    pub west: i32,
    /// When it was fetched, in Unix seconds.
    pub fetched_at: i64,
}

/// The cell the operator tapped, and the gang that holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedCell {
    /// Its south edge, in degrees.
    pub south: f64,
    /// Its west edge, in degrees.
    pub west: f64,
    /// Its north edge, in degrees.
    pub north: f64,
    /// Its east edge, in degrees.
    pub east: f64,
    /// The gang's name, as the site gives it.
    pub gang: String,
    /// The gang's color, `0xRRGGBB`.
    pub color: u32,
    /// The access points the site credits there.
    pub count: u32,
    /// `count`, worded: `1 AP`, `12 APs`.
    pub count_line: String,
}

impl SelectedCell {
    fn of(held: &Held) -> Self {
        let edge = |start: i32, step: i32| degrees(i64::from(start) + i64::from(step));
        Self {
            south: degrees(i64::from(held.lat)),
            west: degrees(i64::from(held.lng)),
            north: edge(held.lat, held.lat_step),
            east: edge(held.lng, held.lng_step),
            gang: held.name.clone(),
            color: held.color.rgb(),
            count: held.count,
            count_line: words::territory_aps(held.count),
        }
    }
}

/// Degrees for `micro` micro-degrees.
fn degrees(micro: i64) -> f64 {
    // Within ±181°, well inside an `f64`'s exact integers.
    micro as f64 / 1_000_000.0
}

/// The overlay's preferences, which the phone keeps and sends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerritoryPrefs {
    /// The overlay is on.
    pub shown: bool,
    /// How old a stored tile may grow before a view asks for it again.
    pub refresh: RefreshAge,
}

/// How old a stored tile may grow before a view asks for it again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RefreshAge {
    /// 30 minutes.
    HalfHour,
    /// One hour.
    OneHour,
    /// Two hours.
    TwoHours,
    /// Three hours.
    #[default]
    ThreeHours,
    /// Six hours.
    SixHours,
    /// Twelve hours.
    TwelveHours,
    /// 24 hours.
    OneDay,
    /// A stored tile is never asked for again by a view. REFRESH still asks.
    Never,
}

impl RefreshAge {
    /// The age, or `None` for [`Self::Never`].
    #[must_use]
    pub const fn age(self) -> Option<Duration> {
        const HOUR: u64 = 3600;
        let secs = match self {
            Self::HalfHour => HOUR / 2,
            Self::OneHour => HOUR,
            Self::TwoHours => 2 * HOUR,
            Self::ThreeHours => 3 * HOUR,
            Self::SixHours => 6 * HOUR,
            Self::TwelveHours => 12 * HOUR,
            Self::OneDay => 24 * HOUR,
            Self::Never => return None,
        };
        Some(Duration::from_secs(secs))
    }
}

/// Where the map's camera rests: its bounds in degrees and its zoom. Its `Debug` prints the zoom
/// alone, since the bounds say where the operator is.
#[derive(Clone, Copy, PartialEq)]
pub struct MapCamera {
    /// The view's south edge, in degrees.
    pub south: f64,
    /// The view's west edge, in degrees: east of `east` when the view crosses the antimeridian.
    pub west: f64,
    /// The view's north edge, in degrees.
    pub north: f64,
    /// The view's east edge, in degrees.
    pub east: f64,
    /// The map's zoom.
    pub zoom: f64,
}

impl fmt::Debug for MapCamera {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapCamera").field("zoom", &self.zoom).finish_non_exhaustive()
    }
}

/// The territory overlay, as the Map tab shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct TerritoryModel {
    /// Where the overlay stands.
    pub state: TerritoryState,
    /// How old the oldest stored tile in view is: a hint, a warning once past the setting.
    pub age: Option<TextLine>,
    /// The lowest zoom the overlay asks, reads and draws at: [`DRAW_ZOOM`].
    pub draw_zoom: f64,
    /// The zoom from which every cell is read alone: [`MERGE_ZOOM`].
    pub merge_zoom: f64,
    /// Moves on each commit to the stored territories, and only then.
    pub revision: u64,
    /// The state worded, when something is in the way. `None` while off or ready.
    pub line: Option<TextLine>,
    /// The last failure worded, until a commit, a key change or the overlay turned off.
    pub told: Option<TextLine>,
    /// The cell the operator tapped, read again on each commit. `None` while the overlay is off.
    pub selected: Option<SelectedCell>,
}

/// Where the territory overlay stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerritoryState {
    /// The overlay is off.
    Off,
    /// No WDGWars key is set.
    NeedsKey,
    /// The camera is not reported yet, or is zoomed out past the overlay's least zoom.
    ZoomedOut,
    /// A fetch runs, or one is about to for a tile never stored.
    Fetching,
    /// Every tile in view is stored.
    Ready,
    /// A tile in view was never stored, and nothing can ask for it now.
    PartlyMissing,
}

/// What a job is asked to do: plan for a view, and fetch what is due. No `Debug`: it holds the
/// view.
pub(crate) struct Ask {
    view: Bounds,
    zoom: f64,
    age: Option<Duration>,
    cancel: Arc<AtomicBool>,
}

/// A tapped point to read the cell of, at the overlay's pick number `seq` and `revision`. No
/// `Debug`: it holds the point.
pub(crate) struct Pick {
    pub(crate) lat: f64,
    pub(crate) lon: f64,
    seq: u64,
    revision: u64,
}

/// How a job ended.
pub(crate) enum Outcome {
    /// Nothing in view was due.
    NothingDue,
    /// A region was fetched and committed.
    Fetched,
    /// A fetch stored nothing.
    Failed(FetchError),
    /// The job panicked before it reported.
    Stopped,
}

/// A job's report.
pub(crate) struct Report {
    /// The view's stored tiles as the job last read them, `None` when it did not report.
    pub(crate) view: Option<ViewSummary>,
    /// How it ended.
    pub(crate) outcome: Outcome,
}

/// What the stored tiles of a planned view come to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ViewSummary {
    /// When the oldest stored tile was fetched, in Unix seconds.
    oldest: Option<i64>,
    /// A tile of the view was never stored.
    missing: bool,
}

impl ViewSummary {
    /// A view no job has read: nothing in it is known to be stored.
    const UNKNOWN: Self = Self { oldest: None, missing: true };
}

/// The job running.
struct Running {
    cancel: Arc<AtomicBool>,
    /// It has planned a region and is fetching it.
    fetching: bool,
    /// CANCEL, the overlay turned off or a key change asked it to end.
    canceled: bool,
    /// The tiles covering the view it plans for.
    tiles: Vec<Region>,
}

/// The territory overlay's state (the module's `//!`). It holds no key.
#[derive(Default)]
pub(crate) struct Overlay {
    prefs: TerritoryPrefs,
    camera: Option<MapCamera>,
    visible: bool,
    key_set: bool,
    job: Option<Running>,
    /// When to plan next, while the overlay asks.
    plan_at: Option<Instant>,
    /// Automatic requests wait until then.
    held_until: Option<Instant>,
    /// REFRESH asked for this view's tiles, and a plan has not yet found nothing due.
    refreshing: bool,
    /// REFRESH was pressed while a canceled job had yet to report.
    refresh_queued: bool,
    /// The last job's reading of its view.
    summary: ViewSummary,
    /// The tiles covering the view [`Self::summary`] was read for. Beside it, not in it:
    /// [`ViewSummary`]'s `Debug` would print where the view is.
    summary_tiles: Vec<Region>,
    revision: u64,
    told: Option<TextLine>,
    /// The cell the operator tapped, as last read.
    selected: Option<Held>,
    /// The revision [`Self::selected`] was read at.
    selected_at: u64,
    /// The last pick number given.
    picks: u64,
    /// The pick number of the read in flight, if any.
    picking: Option<u64>,
}

impl Overlay {
    /// The overlay off, with a WDGWars key set or not. Before a job reports, nothing in view is
    /// known to be stored.
    pub(crate) fn new(key_set: bool) -> Self {
        Self { key_set, summary: ViewSummary::UNKNOWN, ..Self::default() }
    }

    /// The camera rested at `camera`. Over other tiles, it ends a refresh.
    pub(crate) fn camera(&mut self, camera: MapCamera, now: Instant) {
        let before = self.tiles();
        self.camera = Some(camera);
        if self.tiles() != before {
            self.refreshing = false;
            self.refresh_queued = false;
        }
        self.plan_at = self.asks().then(|| (now + SETTLE).max(self.after_hold(now)));
    }

    /// The phone sent `prefs`. Turned off, a running fetch is canceled and any failure and hold
    /// forgotten.
    pub(crate) fn prefs(&mut self, prefs: TerritoryPrefs, now: Instant) -> Option<Ask> {
        if prefs == self.prefs {
            return None;
        }
        self.prefs = prefs;
        if !prefs.shown {
            self.cancel_job();
            self.deselect();
            self.told = None;
            self.held_until = None;
            self.refreshing = false;
            self.refresh_queued = false;
            self.plan_at = None;
            return None;
        }
        self.replan(now);
        self.due(now)
    }

    /// The WDGWars key changed: set, cleared or replaced. A running job, which holds the old key,
    /// is canceled without a hold, and the last failure is forgotten.
    pub(crate) fn key(&mut self, set: bool, now: Instant) -> Option<Ask> {
        self.key_set = set;
        self.told = None;
        self.cancel_job();
        self.replan(now);
        self.due(now)
    }

    /// The map came on screen, or left it.
    pub(crate) fn visible(&mut self, visible: bool, now: Instant) -> Option<Ask> {
        if visible == self.visible {
            return None;
        }
        self.visible = visible;
        self.replan(now);
        self.due(now)
    }

    /// The operator's REFRESH: ask at once for the view's tiles past [`MIN_REFETCH`], ignoring a
    /// hold. During a live job it starts nothing; during a canceled one it runs as that job
    /// reports.
    pub(crate) fn refresh(&mut self, now: Instant) -> Option<Ask> {
        if !self.asks() {
            return None;
        }
        if let Some(job) = &self.job {
            if job.canceled {
                self.refresh_queued = true;
            }
            return None;
        }
        self.refreshing = true;
        self.held_until = None;
        self.plan_at = Some(now);
        self.due(now)
    }

    /// The operator's CANCEL: end a running fetch and hold automatic requests as a failure does.
    pub(crate) fn cancel(&mut self, now: Instant) {
        if !self.prefs.shown {
            return;
        }
        self.cancel_job();
        let end = now + FAILED_HOLD;
        self.held_until = Some(end);
        self.refreshing = false;
        self.refresh_queued = false;
        // A running job's report plans.
        self.plan_at = (self.job.is_none() && self.asks()).then_some(end);
    }

    /// The operator tapped the map at `lat`, `lon`. Returns the read to run: none while the overlay
    /// is off or the camera is below [`DRAW_ZOOM`], and none when the tap is on the selected cell,
    /// which it clears. Each tap drops a read in flight.
    pub(crate) fn tap(&mut self, lat: f64, lon: f64) -> Option<Pick> {
        if !self.prefs.shown {
            return None;
        }
        let zoom = self.camera?.zoom;
        if band(zoom) == TerritoryBand::Hidden {
            return None;
        }
        if self.selected.as_ref().is_some_and(|held| held.contains(lat, lon)) {
            self.deselect();
            return None;
        }
        Some(self.next_pick(lat, lon))
    }

    /// A read of `pick`'s point found `held`. Applies it when `pick` is the latest and was read at
    /// the current revision. Read at an older one, returns the same point to read again: a commit
    /// came during the read.
    pub(crate) fn picked(&mut self, pick: Pick, held: Option<Held>) -> Option<Pick> {
        if self.picking != Some(pick.seq) {
            return None;
        }
        if pick.revision != self.revision {
            return Some(Pick { revision: self.revision, ..pick });
        }
        self.picking = None;
        self.selected = held;
        self.selected_at = pick.revision;
        None
    }

    /// After a commit, the read of the selected cell at its center, when no read is in flight: an
    /// in-flight read's older revision reads it again.
    pub(crate) fn repick(&mut self) -> Option<Pick> {
        if self.picking.is_some() {
            return None;
        }
        let held = self.selected.as_ref()?;
        if self.selected_at == self.revision {
            return None;
        }
        let center = |start: i32, step: i32| degrees(2 * i64::from(start) + i64::from(step)) / 2.0;
        let (lat, lon) = (center(held.lat, held.lat_step), center(held.lng, held.lng_step));
        Some(self.next_pick(lat, lon))
    }

    /// The next pick number's read of `lat`, `lon` at the current revision.
    fn next_pick(&mut self, lat: f64, lon: f64) -> Pick {
        self.picks += 1;
        self.picking = Some(self.picks);
        Pick { lat, lon, seq: self.picks, revision: self.revision }
    }

    /// Clear the selection, and drop a read in flight.
    fn deselect(&mut self) {
        self.selected = None;
        self.picking = None;
    }

    /// The app is shutting down: end a running fetch.
    pub(crate) fn shut_down(&mut self) {
        self.cancel_job();
    }

    /// When [`Self::due`] next starts a job: `None` while one runs or nothing is planned.
    pub(crate) fn wake_at(&self) -> Option<Instant> {
        if self.job.is_some() || !self.asks() { None } else { self.plan_at }
    }

    /// The job to start now, if a plan is due.
    pub(crate) fn due(&mut self, now: Instant) -> Option<Ask> {
        if self.job.is_some() || !self.asks() || self.plan_at? > now {
            return None;
        }
        let (view, zoom) = self.view()?;
        self.plan_at = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let tiles = Region::covering(view);
        self.job =
            Some(Running { cancel: Arc::clone(&cancel), fetching: false, canceled: false, tiles });
        let age = if self.refreshing { Some(MIN_REFETCH) } else { self.prefs.refresh.age() };
        Some(Ask { view, zoom, age, cancel })
    }

    /// The running job planned a region and is fetching it.
    pub(crate) fn fetching(&mut self) {
        if let Some(job) = &mut self.job {
            job.fetching = true;
        }
    }

    /// The running job ended with `report`. Returns the next job when it is due at once.
    pub(crate) fn reported(&mut self, report: Report, now: Instant) -> Option<Ask> {
        let job = self.job.take();
        let canceled = job.as_ref().is_some_and(|job| job.canceled);
        if let (Some(view), Some(job)) = (report.view, job) {
            self.summary = view;
            self.summary_tiles = job.tiles;
        }
        let outcome = match report.outcome {
            // The request may fail before the job reads its cancel.
            Outcome::Failed(_) if canceled => Outcome::Failed(FetchError::Canceled),
            outcome => outcome,
        };
        let next = match outcome {
            Outcome::Fetched => {
                self.revision += 1;
                self.told = None;
                self.after_hold(now)
            }
            Outcome::NothingDue => {
                self.refreshing = false;
                now + REPLAN_EVERY
            }
            Outcome::Failed(FetchError::Canceled) => {
                // CANCEL set its hold and a key change sets none. The overlay turned off forgot
                // any, and turned on again it asks at once.
                self.refreshing = false;
                self.after_hold(now)
            }
            Outcome::Failed(error) => {
                self.tell(words::territory_failed(&error));
                self.hold(now + FAILED_HOLD)
            }
            Outcome::Stopped => {
                self.tell(words::TERRITORY_STOPPED.to_owned());
                self.hold(now + FAILED_HOLD)
            }
        };
        if std::mem::take(&mut self.refresh_queued) && self.asks() {
            // REFRESH pressed while this job was canceled.
            self.refreshing = true;
            self.held_until = None;
            self.plan_at = Some(now);
            return self.due(now);
        }
        // Something asked for a plan during the job, such as a camera: plan for it, though not
        // inside a hold.
        let next = match self.plan_at {
            Some(asked) => next.min(asked.max(self.after_hold(now))),
            None => next,
        };
        self.plan_at = self.asks().then_some(next);
        self.due(now)
    }

    /// The overlay's model as of `now`, and `unix_now` in Unix seconds.
    pub(crate) fn model(&self, now: Instant, unix_now: i64) -> TerritoryModel {
        let state = self.state(now);
        let age = match state {
            TerritoryState::Fetching | TerritoryState::Ready | TerritoryState::PartlyMissing => {
                self.summary().oldest.map(|oldest| {
                    let past = tile_due(unix_now, Some(oldest), self.prefs.refresh.age());
                    let tone = if past { Tone::Warning } else { Tone::Hint };
                    TextLine::new(words::territory_age(unix_now.saturating_sub(oldest)), tone)
                })
            }
            TerritoryState::Off | TerritoryState::NeedsKey | TerritoryState::ZoomedOut => None,
        };
        let line = match state {
            TerritoryState::Off | TerritoryState::Ready => None,
            TerritoryState::NeedsKey => Some((words::TERRITORY_NEEDS_KEY, Tone::Warning)),
            TerritoryState::ZoomedOut => Some((words::TERRITORY_ZOOM_IN, Tone::Hint)),
            TerritoryState::Fetching => Some((words::TERRITORY_FETCHING, Tone::Hint)),
            TerritoryState::PartlyMissing => Some((words::TERRITORY_PART_MISSING, Tone::Warning)),
        };
        TerritoryModel {
            state,
            age,
            draw_zoom: DRAW_ZOOM,
            merge_zoom: MERGE_ZOOM,
            revision: self.revision,
            line: line.map(|(text, tone)| TextLine::new(text, tone)),
            told: self.told.clone(),
            selected: self.selected.as_ref().filter(|_| self.prefs.shown).map(SelectedCell::of),
        }
    }

    /// Where the overlay stands, in the order the module's `//!` gives.
    fn state(&self, now: Instant) -> TerritoryState {
        if !self.prefs.shown {
            return TerritoryState::Off;
        }
        if !self.key_set {
            return TerritoryState::NeedsKey;
        }
        if self.view().is_none() {
            return TerritoryState::ZoomedOut;
        }
        // A canceled fetch reads as ended at once: it commits nothing.
        if self.job.as_ref().is_some_and(|job| job.fetching && !job.canceled) {
            return TerritoryState::Fetching;
        }
        if !self.summary().missing {
            return TerritoryState::Ready;
        }
        let held = self.held_until.is_some_and(|end| end > now);
        if !self.visible || held {
            TerritoryState::PartlyMissing
        } else if self.plan_at.is_some() || self.job.is_some() {
            TerritoryState::Fetching
        } else {
            TerritoryState::Ready
        }
    }

    /// The camera's view and zoom, when it is at [`DRAW_ZOOM`] or closer and its bounds are a box.
    fn view(&self) -> Option<(Bounds, f64)> {
        let camera = self.camera?;
        if band(camera.zoom) == TerritoryBand::Hidden {
            return None;
        }
        let view = Bounds::from_degrees(camera.south, camera.west, camera.north, camera.east)?;
        Some((view, camera.zoom))
    }

    /// The tiles covering the camera's view, when it has one.
    fn tiles(&self) -> Option<Vec<Region>> {
        self.view().map(|(view, _)| Region::covering(view))
    }

    /// The last job's reading, when it was read for the camera's tiles; unknown otherwise.
    fn summary(&self) -> ViewSummary {
        if self.tiles().as_ref() == Some(&self.summary_tiles) {
            self.summary
        } else {
            ViewSummary::UNKNOWN
        }
    }

    /// Whether the overlay asks: visible, on, a key set and the camera close enough.
    fn asks(&self) -> bool {
        self.visible && self.prefs.shown && self.key_set && self.view().is_some()
    }

    /// The soonest an automatic request may go: `now`, or a hold's end.
    fn after_hold(&self, now: Instant) -> Instant {
        self.held_until.map_or(now, |end| end.max(now))
    }

    /// Plan at once, after any hold, while the overlay asks.
    fn replan(&mut self, now: Instant) {
        self.plan_at = self.asks().then(|| self.after_hold(now));
    }

    /// Hold automatic requests until `end`, ending a refresh. Returns `end`. An overlay turned off
    /// during the job holds nothing: off forgets any hold.
    fn hold(&mut self, end: Instant) -> Instant {
        if self.prefs.shown {
            self.held_until = Some(end);
        }
        self.refreshing = false;
        end
    }

    /// Word a failure, unless the overlay was turned off meanwhile.
    fn tell(&mut self, text: String) {
        if self.prefs.shown {
            self.told = Some(TextLine::new(text, Tone::Fault));
        }
    }

    fn cancel_job(&mut self) {
        if let Some(job) = &mut self.job {
            job.cancel.store(true, Ordering::Relaxed);
            job.canceled = true;
        }
    }
}

/// The job: plan for `ask`'s view against the territories at `path`, fetch the region due through
/// `client`, stamping it `now` (Unix seconds), and read the view again. Blocking. `fetching` runs
/// once a region is planned, before it is asked for. A missing file holds no tile; the fetch
/// creates it and its directory.
pub(crate) fn fetch(
    path: &Path,
    client: &Client,
    ask: &Ask,
    now: i64,
    fetching: impl FnOnce(),
) -> Report {
    let stored = stored_in(path, ask.view);
    let Some(region) = next_request(ask.view, ask.zoom, &stored, now, ask.age) else {
        return Report { view: Some(summary(ask.view, &stored)), outcome: Outcome::NothingDue };
    };
    fetching();
    tracing::debug!(tiles = region.tiles(), "fetching WDGWars territories");
    let outcome = match fetch_region(path, client, region, ask, now) {
        Ok(fetched) => {
            tracing::debug!(
                tiles = fetched.tiles,
                cells = fetched.cells,
                "fetched WDGWars territories"
            );
            Outcome::Fetched
        }
        Err(FetchError::Canceled) => {
            tracing::debug!("the WDGWars territory fetch was canceled");
            Outcome::Failed(FetchError::Canceled)
        }
        Err(error) => {
            tracing::warn!(%error, "fetching WDGWars territories");
            Outcome::Failed(error)
        }
    };
    Report { view: Some(summary(ask.view, &stored_in(path, ask.view))), outcome }
}

/// Fetch `region` into the file at `path`, keeping the view's tiles through the trim.
fn fetch_region(
    path: &Path,
    client: &Client,
    region: Region,
    ask: &Ask,
    now: i64,
) -> Result<Fetched, FetchError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(TerritoryError::Io)?;
    }
    let mut territories = Territories::open(path)?;
    client.fetch(region, &Region::covering(ask.view), &mut territories, now, &ask.cancel)
}

/// The stored tiles that meet `view`: none when the file is missing or cannot be read, which the
/// next fetch rebuilds.
fn stored_in(path: &Path, view: Bounds) -> Vec<Tile> {
    if !path.exists() {
        return Vec::new();
    }
    match Reader::open(path).and_then(|reader| reader.tiles_in(view)) {
        Ok(tiles) => tiles,
        Err(error) => {
            tracing::warn!(%error, "reading the stored WDGWars territories");
            Vec::new()
        }
    }
}

/// The held cell at `lat`, `lon` in the territories at `path`. Blocking. `None` for an unheld
/// cell, a tile not stored, or a missing file; a read that fails is logged, without the point, and
/// reads as `None`.
pub(crate) fn pick(path: &Path, lat: f64, lon: f64) -> Option<Held> {
    if !path.exists() {
        return None;
    }
    match Reader::open(path).and_then(|reader| reader.cell_at(lat, lon)) {
        Ok(held) => held,
        Err(error) => {
            tracing::warn!(%error, "reading the tapped WDGWars territory cell");
            None
        }
    }
}

/// The cells and stored tiles in `view` from the territories at `path`, tagged `revision` and
/// `band`, at most `cap` cells, merged into runs with `merge`. Blocking. A missing file, or one no
/// import has filled, gives an empty view with no step; a read that fails is logged, without the
/// view, and gives an empty view.
pub(crate) fn read_view(
    path: &Path,
    view: Bounds,
    cap: usize,
    merge: bool,
    revision: u64,
    band: TerritoryBand,
) -> TerritoryCells {
    let empty = TerritoryCells::View(TerritoryView::empty(revision, band));
    if !path.exists() {
        return empty;
    }
    let read = match Reader::open(path).and_then(|reader| reader.view_in(view, cap, merge)) {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(%error, "reading the WDGWars territory cells in view");
            return empty;
        }
    };
    let ViewIn { cells, tiles } = read;
    let view = match cells {
        CellsIn::NoData => return empty,
        CellsIn::OverCap => return TerritoryCells::TooMany { revision },
        CellsIn::View(view) => view,
    };
    let cells = view
        .runs
        .iter()
        .map(|run| CellRun {
            south: degrees(i64::from(run.lat)),
            west: degrees(i64::from(run.lng)),
            cells: run.cells,
            color: run.color.rgb(),
        })
        .collect();
    let tiles = tiles
        .iter()
        .map(|tile| StoredTile {
            south: i32::from(tile.lat),
            west: i32::from(tile.lng),
            fetched_at: tile.fetched_at,
        })
        .collect();
    let step =
        GridStep { lat: degrees(i64::from(view.lat_step)), lng: degrees(i64::from(view.lng_step)) };
    TerritoryCells::View(TerritoryView { revision, band, step: Some(step), cells, tiles })
}

/// What `stored`, read for `view`, comes to.
fn summary(view: Bounds, stored: &[Tile]) -> ViewSummary {
    let tiles: u32 = Region::covering(view).iter().map(|region| region.tiles()).sum();
    let held = u32::try_from(stored.len()).unwrap_or(u32::MAX);
    ViewSummary { oldest: stored.iter().map(|tile| tile.fetched_at).min(), missing: held < tiles }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera over a box near 0° N 0° E at `zoom`.
    fn camera(zoom: f64) -> MapCamera {
        MapCamera { south: 0.2, west: 0.2, north: 0.4, east: 0.4, zoom }
    }

    /// An overlay on, keyed and visible, its camera just rested at zoom 8.
    fn asking(now: Instant) -> Overlay {
        let mut overlay = Overlay::new(true);
        overlay.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
        overlay.visible(true, now);
        overlay.camera(camera(8.0), now);
        overlay
    }

    fn report(oldest: Option<i64>, missing: bool, outcome: Outcome) -> Report {
        Report { view: Some(ViewSummary { oldest, missing }), outcome }
    }

    /// Give `overlay` a reading of its camera's view, as a job's report would.
    fn read(overlay: &mut Overlay, oldest: Option<i64>, missing: bool) {
        overlay.summary = ViewSummary { oldest, missing };
        overlay.summary_tiles = overlay.tiles().expect("a view");
    }

    #[test]
    fn territory_state_follows_the_order_when_each_condition_breaks_in_turn() {
        let now = Instant::now();
        let mut overlay = Overlay::new(false);
        assert_eq!(overlay.model(now, 0).state, TerritoryState::Off);
        assert_eq!(overlay.model(now, 0).line, None);

        overlay.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
        let needs_key = overlay.model(now, 0);
        assert_eq!(needs_key.state, TerritoryState::NeedsKey);
        assert_eq!(needs_key.line, Some(TextLine::new(words::TERRITORY_NEEDS_KEY, Tone::Warning)));

        overlay.key(true, now);
        assert_eq!(overlay.model(now, 0).state, TerritoryState::ZoomedOut, "no camera yet");
        overlay.camera(camera(5.9), now);
        assert_eq!(overlay.model(now, 0).state, TerritoryState::ZoomedOut);
        assert_eq!(overlay.model(now, 0).draw_zoom, 6.0);

        // Hidden, a view never stored cannot be asked for.
        overlay.camera(camera(8.0), now);
        read(&mut overlay, None, true);
        assert_eq!(overlay.model(now, 0).state, TerritoryState::PartlyMissing);

        // Visible, the plan is pending.
        assert_eq!(overlay.visible(true, now).map(|_| ()), Some(()));
        assert_eq!(overlay.model(now, 0).state, TerritoryState::Fetching);
        overlay.fetching();
        assert_eq!(overlay.model(now, 0).state, TerritoryState::Fetching);

        let ready = report(Some(0), false, Outcome::Fetched);
        assert!(overlay.reported(ready, now).is_some(), "a commit plans again at once");
        assert_eq!(overlay.model(now, 0).state, TerritoryState::Ready);
        assert_eq!(overlay.model(now, 0).line, None);
    }

    #[test]
    fn territory_state_reads_partly_missing_when_a_failure_holds() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let _ask = overlay.due(now + SETTLE).expect("a plan");
        overlay.fetching();

        let failed = report(None, true, Outcome::Failed(FetchError::RegionTooLarge));
        assert!(overlay.reported(failed, now).is_none(), "held");
        let model = overlay.model(now, 0);
        assert_eq!(model.state, TerritoryState::PartlyMissing);
        assert_eq!(model.line.map(|line| line.tone), Some(Tone::Warning));
        assert_eq!(model.told.map(|told| told.tone), Some(Tone::Fault));
        assert_eq!(overlay.wake_at(), Some(now + FAILED_HOLD));
    }

    #[test]
    fn territory_reads_partly_missing_without_age_when_camera_moves_to_other_tiles_in_a_hold() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let _ask = overlay.due(now + SETTLE).expect("a plan");
        overlay.fetching();
        // The view's tile is stored but stale, and the refetch fails.
        let failed = report(Some(0), false, Outcome::Failed(FetchError::RegionTooLarge));
        assert!(overlay.reported(failed, now).is_none(), "held");
        assert_eq!(overlay.model(now, 3600).state, TerritoryState::Ready);

        // Two degrees east: another tile, never read.
        overlay.camera(MapCamera { south: 0.2, west: 2.2, north: 0.4, east: 2.4, zoom: 8.0 }, now);
        let model = overlay.model(now, 3600);

        assert_eq!(model.state, TerritoryState::PartlyMissing);
        assert_eq!(model.age, None, "the last reading is of another view");
    }

    #[test]
    fn territory_keeps_age_when_camera_moves_within_the_same_tiles() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let _ask = overlay.due(now + SETTLE).expect("a plan");
        overlay.fetching();
        let failed = report(Some(0), false, Outcome::Failed(FetchError::RegionTooLarge));
        assert!(overlay.reported(failed, now).is_none(), "held");

        overlay.camera(MapCamera { south: 0.5, west: 0.5, north: 0.7, east: 0.7, zoom: 9.0 }, now);
        let model = overlay.model(now, 3600);

        assert_eq!(model.state, TerritoryState::Ready);
        assert_eq!(model.age, Some(TextLine::new("1 h old", Tone::Hint)));
    }

    #[test]
    fn territory_age_warns_when_oldest_tile_is_past_the_setting() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let three_hours = 3 * 3600;
        read(&mut overlay, Some(0), false);

        let fresh = overlay.model(now, three_hours - 1).age.expect("an age");
        assert_eq!(fresh, TextLine::new("2 h old", Tone::Hint));
        let past = overlay.model(now, three_hours).age.expect("an age");
        assert_eq!(past, TextLine::new("3 h old", Tone::Warning));
    }

    #[test]
    fn territory_age_words_minutes_hours_and_days_when_tile_ages() {
        assert_eq!(words::territory_age(-5), "under a minute old", "a clock that moved back");
        assert_eq!(words::territory_age(59), "under a minute old");
        assert_eq!(words::territory_age(12 * 60 + 30), "12 min old");
        assert_eq!(words::territory_age(3 * 3600 + 59 * 60), "3 h old");
        assert_eq!(words::territory_age(2 * 86_400 + 5), "2 d old");
    }

    #[test]
    fn territory_aps_words_one_and_many() {
        assert_eq!(words::territory_aps(1), "1 AP");
        assert_eq!(words::territory_aps(12), "12 APs");
        assert_eq!(words::territory_aps(0), "0 APs");
    }

    #[test]
    fn territory_band_reads_each_side_of_each_boundary_when_boundaries_differ() {
        let cases = [
            (5.99, TerritoryBand::Hidden),
            (6.0, TerritoryBand::Merged),
            (7.99, TerritoryBand::Merged),
            (8.0, TerritoryBand::Cells),
            (20.0, TerritoryBand::Cells),
        ];
        for (zoom, expected) in cases {
            assert_eq!(band_between(zoom, 6.0, 8.0), expected, "{zoom}");
        }
    }

    #[test]
    fn territory_band_reads_hidden_when_zoom_is_not_finite() {
        for zoom in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(band(zoom), TerritoryBand::Hidden, "{zoom}");
            assert_eq!(band_between(zoom, 6.0, 8.0), TerritoryBand::Hidden, "{zoom}");
        }
    }

    #[test]
    fn territory_band_reads_cells_from_draw_zoom_when_boundaries_are_published() {
        // The site sends no cells below `MIN_ZOOM`, and merging starts no sooner than drawing.
        const { assert!(DRAW_ZOOM >= MIN_ZOOM) };
        const { assert!(MERGE_ZOOM >= DRAW_ZOOM) };
        assert_eq!(band(DRAW_ZOOM - 0.01), TerritoryBand::Hidden);
        assert_eq!(band(DRAW_ZOOM), TerritoryBand::Cells, "nothing is merged");
        assert_eq!(band(MERGE_ZOOM), TerritoryBand::Cells);
    }

    /// A tap at a point near 0° N 0° E, and the read it asks for.
    fn tapped(overlay: &mut Overlay) -> Pick {
        overlay.tap(0.51, 0.51).expect("a read")
    }

    /// A held cell near 0° N 0° E, of `count` APs.
    fn held(count: u32) -> Held {
        Held {
            lat: 500_000,
            lng: 500_000,
            lat_step: 20_000,
            lng_step: 20_000,
            gang: 7,
            name: "Synthetic Gang".to_owned(),
            color: wartui_core::territory::Color::from_hex("#123456").expect("a color"),
            count,
            users: 1,
            user_id: 2,
            relay: 0,
            towers: 0,
        }
    }

    #[test]
    fn territory_drops_pick_when_a_later_tap_overtakes_it() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let first = tapped(&mut overlay);
        let second = tapped(&mut overlay);

        assert!(overlay.picked(first, Some(held(3))).is_none());
        assert_eq!(overlay.model(now, 0).selected, None, "the first read is stale");
        assert!(overlay.picked(second, Some(held(4))).is_none());
        let selected = overlay.model(now, 0).selected.expect("a cell");
        assert_eq!(selected.count, 4);
    }

    #[test]
    fn territory_reads_pick_again_when_it_was_read_at_an_older_revision() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let pick = tapped(&mut overlay);
        // A commit lands while the read runs.
        let _ask = overlay.due(now + SETTLE).expect("a plan");
        let _next = overlay.reported(report(Some(0), false, Outcome::Fetched), now);

        let again = overlay.picked(pick, Some(held(3))).expect("read again");
        assert_eq!(overlay.model(now, 0).selected, None, "nothing applied");
        assert_eq!((again.lat, again.lon), (0.51, 0.51));
        assert!(overlay.repick().is_none(), "a read is in flight");
        assert!(overlay.picked(again, Some(held(5))).is_none());
        assert_eq!(overlay.model(now, 0).selected.map(|cell| cell.count), Some(5));
    }

    #[test]
    fn territory_rereads_selected_cell_at_its_center_when_a_commit_lands() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let pick = tapped(&mut overlay);
        assert!(overlay.picked(pick, Some(held(3))).is_none());
        assert!(overlay.repick().is_none(), "no commit since the read");

        let _ask = overlay.due(now + SETTLE).expect("a plan");
        let _next = overlay.reported(report(Some(0), false, Outcome::Fetched), now);
        let center = overlay.repick().expect("a read");

        assert_eq!((center.lat, center.lon), (0.51, 0.51));
        assert!(overlay.picked(center, None).is_none());
        assert_eq!(overlay.model(now, 0).selected, None, "the commit dropped the cell");
    }

    /// A file at `path` holding two rows of three cells of one gang near 0° N 0° E.
    fn six_cells(path: &Path) {
        use wartui_core::territory::{Cell, Color, Gang, Grid};

        let mut territories = Territories::open(path).expect("the cache opens");
        let region = Region::new(0, 0, 1, 1).expect("a region");
        let mut import = territories.import(region).expect("an import");
        let color = Color::from_hex("#123456").expect("a color");
        let gang = Gang { id: 7, name: "Synthetic Gang".to_owned(), color, logo: None };
        import.gang(&gang).expect("a gang");
        for row in 0..2 {
            for col in 0..3 {
                let (lat, lng) = (500_000 + row * 20_000, 500_000 + col * 20_000);
                let cell =
                    Cell { lat, lng, gang: 7, count: 1, users: 1, user_id: 2, relay: 0, towers: 0 };
                assert!(import.cell(&cell).expect("a cell"));
            }
        }
        let grid = Grid {
            through: "2026-01-01 00:00:00".to_owned(),
            fetched_at: 1_767_225_600,
            lat_step: 20_000,
            lng_step: 20_000,
        };
        import.finish(&grid).expect("the import commits");
    }

    #[test]
    fn territory_read_view_refuses_when_cells_pass_the_cap() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("territories.db");
        six_cells(&path);
        let view = Bounds::from_degrees(0.2, 0.2, 0.8, 0.8).expect("a box");

        let refused = read_view(&path, view, 5, false, 3, TerritoryBand::Cells);
        assert_eq!(refused, TerritoryCells::TooMany { revision: 3 });
        let TerritoryCells::View(read) = read_view(&path, view, 6, false, 3, TerritoryBand::Cells)
        else {
            panic!("a view at the cap");
        };
        assert_eq!(read.cells.len(), 6);
        assert_eq!(read.step, Some(GridStep { lat: 0.02, lng: 0.02 }));
        assert_eq!(read.tiles, [StoredTile { south: 0, west: 0, fetched_at: 1_767_225_600 }]);
        let TerritoryCells::View(merged) =
            read_view(&path, view, 6, true, 3, TerritoryBand::Merged)
        else {
            panic!("a view at the cap");
        };
        let runs: Vec<(f64, f64, u32)> =
            merged.cells.iter().map(|run| (run.south, run.west, run.cells)).collect();
        assert_eq!(runs, [(0.5, 0.5, 3), (0.52, 0.5, 3)]);
    }

    #[test]
    fn territory_read_view_reads_empty_without_step_when_file_is_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let view = Bounds::from_degrees(0.2, 0.2, 0.8, 0.8).expect("a box");
        let read = read_view(&dir.path().join("none.db"), view, 5, false, 2, TerritoryBand::Cells);
        assert_eq!(read, TerritoryCells::View(TerritoryView::empty(2, TerritoryBand::Cells)));
    }

    #[test]
    fn map_bounds_and_point_debug_print_no_coordinate_when_formatted() {
        let bounds = MapBounds { south: 0.25, west: 0.5, north: 0.75, east: 1.25 };
        let point = MapPoint { lat: 0.125, lon: 0.375 };
        assert_eq!(format!("{bounds:?} {point:?}"), "MapBounds { .. } MapPoint { .. }");
    }

    #[test]
    fn map_camera_debug_prints_only_the_zoom_when_formatted() {
        let camera = MapCamera { south: 0.25, west: 0.5, north: 0.75, east: 1.25, zoom: 9.5 };
        let shown = format!("{camera:?}");
        assert_eq!(shown, "MapCamera { zoom: 9.5, .. }");
    }
}
