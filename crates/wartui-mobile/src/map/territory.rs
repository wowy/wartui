//! The WDGWars territory overlay's state: whether it is on, where the camera rests, when to ask
//! the site, what a fetch or KEEP FOR OFFLINE is doing and how fresh the view's data is.
//!
//! [`Overlay`] is pure: it takes tokio's clock for the debounce and the holds, and Unix seconds for
//! a tile's age, so a test on the paused clock decides both. `app` holds it, spawns the [`Job`] it
//! returns, and hands back the [`Report`] or [`KeepReport`]. [`fetch`] and [`keep`] are the jobs'
//! bodies, on the blocking pool.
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
//! again on every pan, and says why until a commit, a key change or the overlay turned off. CANCEL
//! holds as a failure does, without a reason, or the next plan would restart the fetch the operator
//! just stopped. A canceled or failed fetch commits nothing, so the stored data stays drawn.
//!
//! **A key change cancels the running job**, whose request carries the old key, and holds nothing.
//! A canceled job's failure, from CANCEL, the overlay turned off or a key change, reads as the
//! cancel: no reason and no hold of its own. The request may fail before the job reads its cancel,
//! and a 401 on the old key says nothing about the new one.
//!
//! **The overlay asks from [`DRAW_ZOOM`], the boundary below which nothing is drawn.** It is
//! [`MIN_ZOOM`], below which the site sends no cells: the slowest phone or tablet benched draws a
//! view there within a second of the camera's rest. It is never below [`MIN_ZOOM`], and nothing is
//! fetched for a view that would not be drawn.
//!
//! **A cell is merged into a row run only where it cannot be told apart.** The overlay shows where
//! to drive to take one cell, so from [`MERGE_ZOOM`] in every record is one cell. Between
//! [`DRAW_ZOOM`] and [`MERGE_ZOOM`] adjacent cells of one gang are read as one run: there a cell's
//! outline reads as noise, and runs about halve the polygons the map parses. Both are published in
//! [`TerritoryModel`], so Android and iOS draw the same bands. `docs/territory-findings.md` §
//! "The overlay on a phone" holds the bench behind each boundary.
//!
//! **A front end reads the cells for its view itself** ([`read_view`], outside the task), as
//! GeoJSON text the core builds ([`geojson`]), so Android and iOS draw from one builder and the
//! binding carries one string. The answer carries the revision read before it: a commit between
//! the two can only make the tag older than the data, which costs one more read when the newer
//! revision arrives, never a stale draw left standing. A read begun while the model shows the
//! overlay off answers [`TerritoryCells::Off`], not an empty view: the phone may read before the
//! task publishes the overlay turned on, and with every tile fresh no commit would move the
//! revision to prompt a second read. So a front end reads again when the revision moves past the
//! tag, or when the state leaves `Off`. Past [`CELL_CAP`] the answer is a refusal, never a part of
//! the view, and carries its line, so Android and iOS word it alike.
//!
//! **The tapped cell is found by arithmetic on the point and one key read** ([`pick`], on the job
//! channel), not from what is drawn. Each tap takes the next pick number, so only the latest read
//! applies. A read tagged with an older revision is read again, and each commit reads the selected
//! cell again at its center, so a refresh that drops it clears it. Turning the overlay off clears
//! it, and so does a camera resting below [`DRAW_ZOOM`]: nothing drawn there shows which cell it
//! describes. A tap below [`TAP_ZOOM`] selects nothing, since the operator cannot aim at one cell
//! there, but it clears a selection, which the operator would otherwise have to zoom past
//! [`DRAW_ZOOM`] or back in to put away. [`TAP_ZOOM`] is published in [`TerritoryModel`], so Android and iOS agree and no front end
//! repeats the boundary. It is never below [`MERGE_ZOOM`]: a tap selects one cell, so it acts only
//! where every cell is drawn alone.
//!
//! **KEEP FOR OFFLINE shares the one slot.** A keep needs no map view and no zoom: it asks with the
//! overlay on and a key set, around `here`. The operator starts it with the keep-for-offline box's
//! REFRESH, around the phone's position at the press, so pressing again elsewhere refreshes around
//! the new position. With no position at the press it waits for one, for [`KEEP_LOCATE_FOR`],
//! wanting the phone's location meanwhile: the press may come before the location permission is
//! answered or before the first fix, and a line that only says to try again cannot tell the
//! operator that location is off. Its line says why the phone gives no position, when the phone
//! says. It holds no slot while it waits. It fetches only tiles older than one grid rebuild, so
//! REFRESH and keeping are one action. A keep asked for while a view's job runs waits, and starts
//! as that job reports, before the view's next plan; while a keep runs, no view's plan starts, and
//! when it reports the view plans again, since its commits may have stored the view's tiles. The
//! keep is one job for the whole circle ([`keep`]): it plans once and fetches each region in turn,
//! saying how many it plans and when each commits, so the progress and the revision move with each
//! commit. Each fetch passes the whole circle to the trim as `keep`, so a later region never evicts
//! an earlier one. A failure ends it and says why, holds no view's request and is not retried; what
//! landed stays. CANCEL, the overlay turned off, a key change and shutdown cancel it, and a
//! canceled keep's failure reads as the cancel, as a view's does. Off forgets how it ended. A
//! canceled keep reads as ended at once, but holds the slot until its job next reads the cancel,
//! which may be a response away. A KEEP asked for meanwhile is queued behind it, so the press is
//! not lost, and starts as it reports, its ending untold. A later KEEP replaces the queued one.
//! CANCEL, off and shutdown drop it; a key change keeps it, to run with the new key, unless the key
//! was cleared.
//!
//! **What the file holds is read at start and as each job ends**, so the model words it before any
//! fetch: the cells and the oldest tile's age.
//!
//! **The camera's bounds and a keep's center never reach a log.** They say where the operator is.
//! [`MapCamera`]'s `Debug` prints the zoom alone, [`MapBounds`]' and [`MapPoint`]'s print nothing
//! of where they are, an [`Ask`], a [`KeepAsk`], a waiting keep and a [`Pick`] have no `Debug`, and
//! the jobs and the view's read log only counts, bytes, durations and the band, so a phone bench
//! reads them at `debug`. A view's fetch also names its plan's [`Cause`] and the time from the
//! camera's rest, or from the plan for a replan, to the commit.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::time::Instant;
use wartui_app::territory::{
    Client, FetchError, Fetched, KeepPlan, MIN_ZOOM, due as tile_due, next_request,
};
use wartui_core::feed::FeedLoss;
use wartui_core::territory::{
    Bounds, CellsIn, Held, Reader, Region, Territories, TerritoryError, Tile, ViewIn,
};

use crate::model::{TextLine, Tone};
use crate::settings::{Distance, Units};
use crate::wording::map as words;

mod geojson;

/// How long the camera rests before a plan.
pub const SETTLE: Duration = Duration::from_secs(1);

/// How often a view with nothing due is planned again while the overlay asks.
pub const REPLAN_EVERY: Duration = Duration::from_secs(60);

/// How long a failure, or CANCEL, holds automatic requests.
pub const FAILED_HOLD: Duration = Duration::from_secs(60);

/// How long a keep asked for with no position waits for one. It ends at all because the operator
/// may be where the phone never places itself, and the phone's location should not stay wanted
/// for nothing. [`words::KEEP_NO_POSITION`] names it.
pub const KEEP_LOCATE_FOR: Duration = Duration::from_secs(120);

/// The lowest zoom the overlay asks, reads and draws at: [`MIN_ZOOM`], below which the site sends
/// no cells. Frames stay smooth there on every phone and tablet benched, and the slowest draws a
/// view within a second of the camera's rest. See `docs/territory-findings.md` § "The overlay on
/// a phone".
pub const DRAW_ZOOM: f64 = MIN_ZOOM;

/// The zoom from which every cell is read alone. Below it, down to [`DRAW_ZOOM`], adjacent cells
/// of one gang in one row are read as one run: there the grid and a cell's outline read as noise,
/// and runs about halve the polygons the map parses. See `docs/territory-findings.md` § "The
/// overlay on a phone".
pub const MERGE_ZOOM: f64 = 7.5;

/// The zoom from which a tap selects a cell. Below it a tap does nothing: the operator cannot aim
/// at one cell there. At it a cell is about 15 dp, and aimed taps landed at least 9 of 10 on each
/// phone and tablet tried. See `docs/territory-findings.md` § "The overlay on a phone".
pub const TAP_ZOOM: f64 = 9.0;

/// The most cells one view's read returns. Past it the read refuses with
/// [`TerritoryCells::TooMany`]. It is at least 1.25 times the densest padded view benched at
/// [`DRAW_ZOOM`], rounded up for room as the data grows. See `docs/territory-findings.md` § "The
/// overlay on a phone".
pub const CELL_CAP: usize = 60_000;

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

/// Whether a tap at `zoom` selects a cell, given a tap boundary `tap`.
fn taps_at(zoom: f64, tap: f64) -> bool {
    zoom.is_finite() && zoom >= tap
}

/// `here`, when a keep of `meters` can be planned around it.
fn placed(here: Option<(f64, f64)>, meters: f64) -> Option<(f64, f64)> {
    here.filter(|&(lat, lon)| KeepPlan::new(lat, lon, meters).is_some())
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
    /// More than [`CELL_CAP`] cells meet the view: draw none, and show `line` in the map's
    /// territory line while the view stands.
    TooMany {
        /// The revision the read was made at.
        revision: u64,
        /// The refusal worded: zoom in.
        line: TextLine,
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
    /// The held cells as a GeoJSON FeatureCollection: one Polygon per run, south to north, then
    /// west to east, its gang's color in `color` as `#rrggbb`. Exactly
    /// `{"type":"FeatureCollection","features":[]}` when no cell is held.
    pub geojson: String,
    /// How many runs `geojson` holds.
    pub runs: u32,
    /// How many cells the runs hold.
    pub cells: u64,
    /// The stored tiles that meet the view. A part of the view with none has no data, which is not
    /// the same as unheld.
    pub tiles: Vec<StoredTile>,
}

impl TerritoryView {
    /// A view with nothing in it, at `revision` and in `band`.
    #[must_use]
    pub fn empty(revision: u64, band: TerritoryBand) -> Self {
        Self {
            revision,
            band,
            step: None,
            geojson: geojson::EMPTY.to_owned(),
            runs: 0,
            cells: 0,
            tiles: Vec::new(),
        }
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
}

impl RefreshAge {
    /// The age.
    #[must_use]
    pub const fn age(self) -> Duration {
        const HOUR: u64 = 3600;
        let secs = match self {
            Self::HalfHour => HOUR / 2,
            Self::OneHour => HOUR,
            Self::TwoHours => 2 * HOUR,
            Self::ThreeHours => 3 * HOUR,
            Self::SixHours => 6 * HOUR,
            Self::TwelveHours => 12 * HOUR,
            Self::OneDay => 24 * HOUR,
        };
        Duration::from_secs(secs)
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
    /// The zoom from which a tap selects a cell: [`TAP_ZOOM`].
    pub tap_zoom: f64,
    /// Moves on each commit to the stored territories, and only then.
    pub revision: u64,
    /// The state worded, when something is in the way. `None` while off or ready.
    pub line: Option<TextLine>,
    /// The last failure worded, until a commit, a key change or the overlay turned off.
    pub told: Option<TextLine>,
    /// The cell the operator tapped, read again on each commit. `None` while the overlay is off.
    pub selected: Option<SelectedCell>,
    /// KEEP FOR OFFLINE's three radii, worded in the units set.
    pub keep_radii: Vec<KeepChoice>,
    /// KEEP FOR OFFLINE's progress, while a keep waits or runs: the phone offers CANCEL then.
    pub keep_progress: Option<KeepProgress>,
    /// How the last keep ended, until the next starts or the overlay is turned off.
    pub keep_told: Option<TextLine>,
    /// What the phone holds: the cells and the oldest tile's age. `None` until first read.
    pub stored: Option<TextLine>,
}

/// How far around the phone KEEP FOR OFFLINE reaches. The units set decide the distance: miles
/// with feet, kilometers with meters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepRadius {
    /// 50 mi, or 80 km.
    Small,
    /// 100 mi, or 160 km.
    Medium,
    /// 250 mi, or 400 km.
    Large,
}

impl KeepRadius {
    /// Every radius, smallest first.
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    /// The radius in whole miles with feet, or whole kilometers with meters: the number its words
    /// give.
    #[must_use]
    pub const fn whole(self, distance: Distance) -> u32 {
        match (self, distance) {
            (Self::Small, Distance::Feet) => 50,
            (Self::Medium, Distance::Feet) => 100,
            (Self::Large, Distance::Feet) => 250,
            (Self::Small, Distance::Meters) => 80,
            (Self::Medium, Distance::Meters) => 160,
            (Self::Large, Distance::Meters) => 400,
        }
    }

    /// The radius in meters, in `distance`'s units: the circle its words describe.
    #[must_use]
    pub fn meters(self, distance: Distance) -> f64 {
        const MILE_M: f64 = 1_609.344;
        let unit = match distance {
            Distance::Feet => MILE_M,
            Distance::Meters => 1_000.0,
        };
        f64::from(self.whole(distance)) * unit
    }
}

/// One of KEEP FOR OFFLINE's radii, worded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepChoice {
    /// The radius to send back.
    pub radius: KeepRadius,
    /// It, worded in the units set: `50 mi`, `80 km`.
    pub label: String,
}

/// How far KEEP FOR OFFLINE has come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepProgress {
    /// The request it is on, from 1; 0 before it has planned.
    pub on: u32,
    /// How many requests it makes; 0 while it waits for a position or a view's fetch, or plans.
    pub of: u32,
    /// It worded: `waiting for a position`, with why the phone gives none, or `starting`, then
    /// `2 of 5`.
    pub line: String,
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
    age: Duration,
    cancel: Arc<AtomicBool>,
    /// Why the plan was made.
    cause: Cause,
    /// When the plan's timing starts: the camera's rest for [`Cause::Rest`], else when the plan was
    /// first made. A commit's replan keeps it.
    since: Instant,
}

/// Why a view's plan was made, which the fetch's timing log names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Cause {
    /// The camera rested.
    Rest,
    /// The overlay planned by itself: the periodic replan, a hold's end, or the overlay, the key or
    /// the map coming on.
    #[default]
    Replan,
}

impl Cause {
    /// The cause as a log names it.
    const fn name(self) -> &'static str {
        match self {
            Self::Rest => "rest",
            Self::Replan => "replan",
        }
    }
}

/// What the next plan serves: its cause, and when its timing starts, `None` for when the plan is
/// made.
#[derive(Clone, Copy, Default)]
struct Origin {
    cause: Cause,
    since: Option<Instant>,
}

/// A job for the overlay's one slot: a view's plan and fetch, or a keep.
pub(crate) enum Job {
    /// Plan for a view, and fetch what is due.
    View(Ask),
    /// Keep the territories around a point.
    Keep(KeepAsk),
}

/// What a keep is asked to do: fetch the due tiles of a circle. No `Debug`: it holds the center.
pub(crate) struct KeepAsk {
    lat: f64,
    lon: f64,
    meters: f64,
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
    /// What the file holds as the job ended, `None` when it could not be read.
    pub(crate) stored: Option<Stored>,
}

/// How a keep ended.
pub(crate) enum KeepOutcome {
    /// Every due region was fetched and committed; the circle's tiles hold `cells`.
    Kept { cells: u32 },
    /// It was canceled. What landed before stays.
    Canceled,
    /// A fetch stored nothing, and the keep ended there. What landed before stays.
    Failed(FetchError),
    /// The job panicked before it reported.
    Stopped,
}

/// A keep's report.
pub(crate) struct KeepReport {
    /// How it ended.
    pub(crate) outcome: KeepOutcome,
    /// What the file holds as the keep ended, `None` when it could not be read.
    pub(crate) stored: Option<Stored>,
}

/// What the whole file holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Stored {
    /// The cells its tiles hold.
    cells: u32,
    /// When its oldest tile was fetched, in Unix seconds; `None` with no tile.
    oldest: Option<i64>,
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
    /// Why its plan was made, and when the plan's timing started: a commit's replan keeps both.
    cause: Cause,
    since: Instant,
}

/// KEEP FOR OFFLINE, as the overlay holds it.
#[derive(Default)]
enum Keep {
    /// None asked for.
    #[default]
    Idle,
    /// Asked for with no position: it waits for one, without the slot.
    Locating(Locating),
    /// Asked for while a view's job runs: it starts when that job reports.
    Waiting(KeepOrder),
    /// Its job runs.
    Running(Keeping),
}

/// A keep waiting for the slot. No `Debug`: it holds the center.
struct KeepOrder {
    lat: f64,
    lon: f64,
    meters: f64,
    /// The radius worded, for how it ends.
    label: String,
}

/// A keep waiting for a position. It holds none.
struct Locating {
    radius: KeepRadius,
    distance: Distance,
    /// When it was asked for.
    since: Instant,
    /// Why the phone's location gives no fix, as last read.
    loss: Option<FeedLoss>,
}

impl Locating {
    /// Its keep around `lat`, `lon`.
    fn order(&self, lat: f64, lon: f64) -> KeepOrder {
        let meters = self.radius.meters(self.distance);
        KeepOrder { lat, lon, meters, label: words::keep_radius(self.radius, self.distance) }
    }

    /// Its progress: none yet, worded with the loss.
    fn progress(&self) -> KeepProgress {
        KeepProgress { on: 0, of: 0, line: words::keep_locating(self.loss) }
    }
}

/// A keep asked for after a canceled one, while that one's job still holds the slot.
enum Next {
    /// With a position: it starts once the canceled job reports.
    Order(KeepOrder),
    /// With none: it waits for one.
    Locating(Locating),
}

/// A keep's job running.
struct Keeping {
    cancel: Arc<AtomicBool>,
    /// CANCEL, the overlay turned off, a key change or the app's shutdown asked it to end.
    canceled: bool,
    /// The request it is on, from 1.
    on: u32,
    /// How many requests it makes, once planned.
    of: u32,
    /// The radius worded, for how it ends.
    label: String,
    /// A keep asked for after this one was canceled: it starts once this one reports.
    next: Option<Next>,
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
    /// What the next plan serves.
    origin: Origin,
    /// Automatic requests wait until then.
    held_until: Option<Instant>,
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
    /// KEEP FOR OFFLINE.
    keep: Keep,
    /// How the last keep ended.
    keep_told: Option<TextLine>,
    /// What the file held when last read.
    stored: Option<Stored>,
}

impl Overlay {
    /// The overlay off, with a WDGWars key set or not. Before a job reports, nothing in view is
    /// known to be stored.
    pub(crate) fn new(key_set: bool) -> Self {
        Self { key_set, summary: ViewSummary::UNKNOWN, ..Self::default() }
    }

    /// The camera rested at `camera`. Below [`DRAW_ZOOM`], it clears the selection and drops a
    /// read in flight.
    pub(crate) fn camera(&mut self, camera: MapCamera, now: Instant) {
        self.camera = Some(camera);
        if band(camera.zoom) == TerritoryBand::Hidden {
            self.deselect();
        }
        self.plan_at = self.asks().then(|| (now + SETTLE).max(self.after_hold(now)));
        self.origin = Origin { cause: Cause::Rest, since: Some(now) };
    }

    /// The phone sent `prefs`. Turned off, a running fetch and a keep are canceled, and any
    /// failure, hold and keep's end forgotten.
    pub(crate) fn prefs(&mut self, prefs: TerritoryPrefs, now: Instant) -> Option<Job> {
        if prefs == self.prefs {
            return None;
        }
        self.prefs = prefs;
        if !prefs.shown {
            self.cancel_job();
            self.cancel_keep_job();
            self.keep_told = None;
            self.deselect();
            self.told = None;
            self.held_until = None;
            self.plan_at = None;
            return None;
        }
        self.replan(now);
        self.due(now)
    }

    /// The WDGWars key changed: set, cleared or replaced. A running job or keep, which holds the
    /// old key, is canceled without a hold, and the last failure is forgotten.
    pub(crate) fn key(&mut self, set: bool, now: Instant) -> Option<Job> {
        self.key_set = set;
        self.told = None;
        self.cancel_job();
        // It reads as canceled. A keep queued behind a canceled one stays, to run with the new
        // key, unless the key was cleared.
        match &mut self.keep {
            Keep::Idle => {}
            Keep::Locating(_) | Keep::Waiting(_) => {
                self.keep = Keep::Idle;
                self.keep_told = Some(TextLine::new(words::KEEP_CANCELED, Tone::Hint));
            }
            Keep::Running(keeping) => {
                keeping.cancel.store(true, Ordering::Relaxed);
                keeping.canceled = true;
                if !set && keeping.next.take().is_some() {
                    self.keep_told = Some(TextLine::new(words::KEEP_CANCELED, Tone::Hint));
                }
            }
        }
        self.replan(now);
        self.due(now)
    }

    /// The map came on screen, or left it.
    pub(crate) fn visible(&mut self, visible: bool, now: Instant) -> Option<Job> {
        if visible == self.visible {
            return None;
        }
        self.visible = visible;
        self.replan(now);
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
        // A running job's report plans.
        self.plan_at = (self.job.is_none() && self.asks()).then_some(end);
        self.origin = Origin::default();
    }

    /// The operator tapped the map at `lat`, `lon`. Returns the read to run: none while the overlay
    /// is off or the camera is below [`TAP_ZOOM`], and none when the tap is on the selected cell,
    /// which it clears. Each tap drops a read in flight. Between [`DRAW_ZOOM`] and [`TAP_ZOOM`] a
    /// tap selects nothing but clears a selection made closer in, so the operator can still put it
    /// away after zooming out.
    pub(crate) fn tap(&mut self, lat: f64, lon: f64) -> Option<Pick> {
        if !self.prefs.shown {
            return None;
        }
        let zoom = self.camera?.zoom;
        if !taps_at(zoom, DRAW_ZOOM) {
            return None;
        }
        if !taps_at(zoom, TAP_ZOOM)
            || self.selected.as_ref().is_some_and(|held| held.contains(lat, lon))
        {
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

    /// The app is shutting down: end a running fetch and a keep.
    pub(crate) fn shut_down(&mut self) {
        self.cancel_job();
        self.cancel_keep_job();
    }

    /// The operator's KEEP FOR OFFLINE at `radius` in `distance`'s units, around `here`. Ignored
    /// with the overlay off, no key, or a keep already waiting or running and not canceled. With no
    /// position it waits for one ([`Self::located`]). While a canceled keep's job still runs it is
    /// queued behind it, a later one replacing it, and starts as that job reports. While a view's
    /// job runs it waits for the slot; otherwise it starts, whatever the map shows.
    pub(crate) fn keep(
        &mut self,
        radius: KeepRadius,
        here: Option<(f64, f64)>,
        distance: Distance,
        now: Instant,
    ) -> Option<Job> {
        if !self.prefs.shown || !self.key_set {
            return None;
        }
        match &self.keep {
            Keep::Idle => {}
            Keep::Running(keeping) if keeping.canceled => {}
            Keep::Locating(_) | Keep::Waiting(_) | Keep::Running(_) => return None,
        }
        self.keep_told = None;
        let locating = Locating { radius, distance, since: now, loss: None };
        let next = match placed(here, radius.meters(distance)) {
            Some((lat, lon)) => Next::Order(locating.order(lat, lon)),
            None => Next::Locating(locating),
        };
        self.queue_keep(next, now)
    }

    /// While a keep waits for a position: `here`, the position now, and `loss`, why the phone's
    /// location gives none. A position starts the keep around it, as [`Self::keep`] would; with
    /// none the keep words `loss`, and ends once [`KEEP_LOCATE_FOR`] has passed since it was asked
    /// for. Returns the job to start.
    pub(crate) fn located(
        &mut self,
        here: Option<(f64, f64)>,
        loss: Option<FeedLoss>,
        now: Instant,
    ) -> Option<Job> {
        let locating = match &mut self.keep {
            Keep::Locating(locating) => locating,
            Keep::Running(Keeping { next: Some(Next::Locating(locating)), .. }) => locating,
            _ => return None,
        };
        if let Some((lat, lon)) = placed(here, locating.radius.meters(locating.distance)) {
            let order = locating.order(lat, lon);
            return self.queue_keep(Next::Order(order), now);
        }
        if now.duration_since(locating.since) < KEEP_LOCATE_FOR {
            locating.loss = loss;
            return None;
        }
        match &mut self.keep {
            Keep::Running(keeping) => keeping.next = None,
            _ => self.keep = Keep::Idle,
        }
        self.keep_told = Some(TextLine::new(words::KEEP_NO_POSITION, Tone::Warning));
        None
    }

    /// Whether a keep waits for a position.
    pub(crate) fn locating(&self) -> bool {
        match &self.keep {
            Keep::Locating(_) => true,
            Keep::Running(keeping) => matches!(keeping.next, Some(Next::Locating(_))),
            Keep::Idle | Keep::Waiting(_) => false,
        }
    }

    /// Take `next` as the keep asked for: queued behind a canceled keep's job that still runs,
    /// else waiting for a position, or for the slot. Returns the job to start.
    fn queue_keep(&mut self, next: Next, now: Instant) -> Option<Job> {
        if let Keep::Running(keeping) = &mut self.keep {
            keeping.next = Some(next);
            return None;
        }
        match next {
            Next::Locating(locating) => {
                self.keep = Keep::Locating(locating);
                None
            }
            Next::Order(order) => {
                self.keep = Keep::Waiting(order);
                self.due(now)
            }
        }
    }

    /// The operator's CANCEL of a keep. One waiting for a position or the slot, or one queued
    /// behind a canceled keep, ends at once; a running one ends when its job next reads the cancel.
    /// Either holds nothing.
    pub(crate) fn cancel_keep(&mut self) {
        let queued = match &mut self.keep {
            Keep::Locating(_) | Keep::Waiting(_) => true,
            Keep::Running(keeping) => keeping.next.is_some(),
            Keep::Idle => false,
        };
        self.cancel_keep_job();
        if queued {
            self.keep_told = Some(TextLine::new(words::KEEP_CANCELED, Tone::Hint));
        }
    }

    /// The running keep planned `of` requests.
    pub(crate) fn keep_planned(&mut self, of: u32) {
        if let Keep::Running(keeping) = &mut self.keep {
            keeping.of = of;
            keeping.on = u32::from(of > 0);
        }
    }

    /// The running keep committed a region: the revision moves, and the keep is on its next
    /// request. Returns the read of the selected cell the commit calls for.
    pub(crate) fn keep_committed(&mut self) -> Option<Pick> {
        self.revision += 1;
        if let Keep::Running(keeping) = &mut self.keep {
            keeping.on = (keeping.on + 1).min(keeping.of);
        }
        self.repick()
    }

    /// The running keep ended with `report`. The view plans again, after any hold, since the
    /// keep's commits may have stored its tiles. Returns the next job when it is due at once.
    pub(crate) fn keep_reported(&mut self, report: KeepReport, now: Instant) -> Option<Job> {
        let (canceled, label, next) = match std::mem::take(&mut self.keep) {
            Keep::Running(keeping) => (keeping.canceled, keeping.label, keeping.next),
            Keep::Idle | Keep::Locating(_) | Keep::Waiting(_) => (true, String::new(), None),
        };
        if let Some(stored) = report.stored {
            self.stored = Some(stored);
        }
        if let Some(next) = next.filter(|_| self.prefs.shown && self.key_set) {
            // A keep queued behind this canceled one: its ending is not told, and the next starts,
            // or waits on for a position.
            self.keep = match next {
                Next::Order(order) => Keep::Waiting(order),
                Next::Locating(locating) => Keep::Locating(locating),
            };
            self.replan(now);
            return self.due(now);
        }
        let outcome = match report.outcome {
            // The request may fail before the job reads its cancel.
            KeepOutcome::Failed(_) if canceled => KeepOutcome::Canceled,
            KeepOutcome::Failed(FetchError::Canceled) => KeepOutcome::Canceled,
            outcome => outcome,
        };
        let told = match outcome {
            KeepOutcome::Canceled => TextLine::new(words::KEEP_CANCELED, Tone::Hint),
            KeepOutcome::Kept { cells } => TextLine::new(words::keep_kept(cells, &label), Tone::Ok),
            KeepOutcome::Failed(error) => {
                TextLine::new(words::territory_failed(&error), Tone::Fault)
            }
            KeepOutcome::Stopped => TextLine::new(words::TERRITORY_STOPPED, Tone::Fault),
        };
        // The overlay turned off during the keep forgot how it ends.
        if self.prefs.shown {
            self.keep_told = Some(told);
        }
        self.replan(now);
        self.due(now)
    }

    /// A read of the whole file found `stored`. Only the first read at start applies: every job
    /// reads it again as it ends.
    pub(crate) fn stored_read(&mut self, stored: Stored) {
        if self.stored.is_none() {
            self.stored = Some(stored);
        }
    }

    /// When [`Self::due`] next starts a job: `None` while one or a keep runs, or nothing is
    /// planned. A keep waiting for a position holds no slot.
    pub(crate) fn wake_at(&self) -> Option<Instant> {
        let slot_held = matches!(self.keep, Keep::Waiting(_) | Keep::Running(_));
        if self.job.is_some() || slot_held || !self.asks() { None } else { self.plan_at }
    }

    /// The job to start now: a keep waiting once the slot is free, else a view's plan that is due.
    /// A view's plan stays set while a keep runs, and runs after it.
    pub(crate) fn due(&mut self, now: Instant) -> Option<Job> {
        if self.job.is_some() {
            return None;
        }
        match std::mem::take(&mut self.keep) {
            Keep::Idle => {}
            locating @ Keep::Locating(_) => self.keep = locating,
            Keep::Waiting(order) => return Some(self.start_keep(order)),
            running @ Keep::Running(_) => {
                self.keep = running;
                return None;
            }
        }
        if !self.asks() || self.plan_at? > now {
            return None;
        }
        let (view, zoom) = self.view()?;
        self.plan_at = None;
        let Origin { cause, since } = std::mem::take(&mut self.origin);
        let since = since.unwrap_or(now);
        let cancel = Arc::new(AtomicBool::new(false));
        let tiles = Region::covering(view);
        self.job = Some(Running {
            cancel: Arc::clone(&cancel),
            fetching: false,
            canceled: false,
            tiles,
            cause,
            since,
        });
        let age = self.prefs.refresh.age();
        Some(Job::View(Ask { view, zoom, age, cancel, cause, since }))
    }

    /// Start `order`'s keep in the slot.
    fn start_keep(&mut self, order: KeepOrder) -> Job {
        let KeepOrder { lat, lon, meters, label } = order;
        let cancel = Arc::new(AtomicBool::new(false));
        self.keep = Keep::Running(Keeping {
            cancel: Arc::clone(&cancel),
            canceled: false,
            on: 0,
            of: 0,
            label,
            next: None,
        });
        Job::Keep(KeepAsk { lat, lon, meters, cancel })
    }

    /// The running job planned a region and is fetching it.
    pub(crate) fn fetching(&mut self) {
        if let Some(job) = &mut self.job {
            job.fetching = true;
        }
    }

    /// The running job ended with `report`. Returns the next job when it is due at once: a keep
    /// that waited for this one comes before the view's next plan.
    pub(crate) fn reported(&mut self, report: Report, now: Instant) -> Option<Job> {
        let job = self.job.take();
        let canceled = job.as_ref().is_some_and(|job| job.canceled);
        let served = job.as_ref().map(|job| Origin { cause: job.cause, since: Some(job.since) });
        if let Some(stored) = report.stored {
            self.stored = Some(stored);
        }
        if let (Some(view), Some(job)) = (report.view, job) {
            self.summary = view;
            self.summary_tiles = job.tiles;
        }
        let outcome = match report.outcome {
            // The request may fail before the job reads its cancel.
            Outcome::Failed(_) if canceled => Outcome::Failed(FetchError::Canceled),
            outcome => outcome,
        };
        if self.plan_at.is_none() {
            // Nothing asked during the job: a commit plans on for what the job served, and any
            // other ending plans anew. What asked set its own origin.
            let fetched = matches!(outcome, Outcome::Fetched);
            self.origin = served.filter(|_| fetched).unwrap_or_default();
        }
        let next = match outcome {
            Outcome::Fetched => {
                self.revision += 1;
                self.told = None;
                self.after_hold(now)
            }
            Outcome::NothingDue => now + REPLAN_EVERY,
            Outcome::Failed(FetchError::Canceled) => {
                // CANCEL set its hold and a key change sets none. The overlay turned off forgot
                // any, and turned on again it asks at once.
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
        // Something asked for a plan during the job, such as a camera: plan for it, though not
        // inside a hold.
        let next = match self.plan_at {
            Some(asked) => next.min(asked.max(self.after_hold(now))),
            None => next,
        };
        self.plan_at = self.asks().then_some(next);
        self.due(now)
    }

    /// The overlay's model as of `now`, and `unix_now` in Unix seconds, worded in `units`.
    pub(crate) fn model(&self, now: Instant, unix_now: i64, units: Units) -> TerritoryModel {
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
            tap_zoom: TAP_ZOOM,
            revision: self.revision,
            line: line.map(|(text, tone)| TextLine::new(text, tone)),
            told: self.told.clone(),
            selected: self.selected.as_ref().filter(|_| self.prefs.shown).map(SelectedCell::of),
            keep_radii: KeepRadius::ALL
                .iter()
                .map(|&radius| KeepChoice {
                    radius,
                    label: words::keep_radius(radius, units.distance),
                })
                .collect(),
            keep_progress: self.keep_progress(),
            keep_told: self.keep_told.clone(),
            stored: self.stored.map(|stored| {
                let age = stored.oldest.map(|oldest| unix_now.saturating_sub(oldest));
                TextLine::new(words::territory_stored(stored.cells, age), Tone::Hint)
            }),
        }
    }

    /// The keep's progress: `Some` while one waits or runs, and not once canceled, as a canceled
    /// fetch reads as ended, unless a keep is queued behind it, which reads as waiting.
    fn keep_progress(&self) -> Option<KeepProgress> {
        let (on, of) = match &self.keep {
            Keep::Idle => return None,
            Keep::Locating(locating) => return Some(locating.progress()),
            Keep::Waiting(_) => (0, 0),
            Keep::Running(keeping) if keeping.canceled => match &keeping.next {
                Some(Next::Locating(locating)) => return Some(locating.progress()),
                Some(Next::Order(_)) => (0, 0),
                None => return None,
            },
            Keep::Running(keeping) => (keeping.on, keeping.of),
        };
        let line =
            if of == 0 { words::KEEP_STARTING.to_owned() } else { words::keep_progress(on, of) };
        Some(KeepProgress { on, of, line })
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
        self.origin = Origin::default();
    }

    /// Hold automatic requests until `end`. Returns `end`. An overlay turned off during the job
    /// holds nothing: off forgets any hold.
    fn hold(&mut self, end: Instant) -> Instant {
        if self.prefs.shown {
            self.held_until = Some(end);
        }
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

    /// End a keep waiting or running, and drop one queued behind it, saying nothing.
    fn cancel_keep_job(&mut self) {
        match &mut self.keep {
            Keep::Idle => {}
            Keep::Locating(_) | Keep::Waiting(_) => self.keep = Keep::Idle,
            Keep::Running(keeping) => {
                keeping.cancel.store(true, Ordering::Relaxed);
                keeping.canceled = true;
                keeping.next = None;
            }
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
        let view = Some(summary(ask.view, &stored));
        return Report { view, outcome: Outcome::NothingDue, stored: read_stored(path) };
    };
    fetching();
    tracing::debug!(tiles = region.tiles(), "fetching WDGWars territories");
    let fetched = fetch_region(path, client, region, ask, now);
    let committed = Instant::now();
    let outcome = match fetched {
        Ok(fetched) => {
            tracing::debug!(
                tiles = fetched.tiles,
                cells = fetched.cells,
                decoded = fetched.decoded,
                waited_ms = millis(fetched.waited),
                imported_ms = millis(fetched.imported),
                trimmed_ms = millis(fetched.trimmed),
                rest_to_commit_ms = millis(committed.saturating_duration_since(ask.since)),
                cause = ask.cause.name(),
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
    let view = Some(summary(ask.view, &stored_in(path, ask.view)));
    Report { view, outcome, stored: read_stored(path) }
}

/// Fetch `region` into the file at `path`, keeping the view's tiles through the trim.
fn fetch_region(
    path: &Path,
    client: &Client,
    region: Region,
    ask: &Ask,
    now: i64,
) -> Result<Fetched, FetchError> {
    let mut territories = writer(path)?;
    client.fetch(region, &Region::covering(ask.view), &mut territories, now, &ask.cancel)
}

/// The writer on the file at `path`, created with its directory when missing.
fn writer(path: &Path) -> Result<Territories, FetchError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(TerritoryError::Io)?;
    }
    Ok(Territories::open(path)?)
}

/// The keep's job: plan `ask`'s circle against the territories at `path`, and fetch its due
/// regions through `client` in turn, nearest first, each stamped `clock()` (Unix seconds) and
/// passing the whole circle as the trim's `keep`. Blocking. `planned` runs once with the count of
/// requests, and `committed` after each region commits. It stops at the first failure or cancel,
/// and what landed before stays.
pub(crate) fn keep(
    path: &Path,
    client: &Client,
    ask: &KeepAsk,
    clock: impl Fn() -> i64,
    planned: impl FnOnce(u32),
    committed: impl Fn(),
) -> KeepReport {
    keep_with(path, ask, clock, planned, committed, |region, keep, territories, now| {
        client.fetch(region, keep, territories, now, &ask.cancel)
    })
}

/// [`keep`], each region fetched through `fetch(region, keep, into, now)`.
fn keep_with(
    path: &Path,
    ask: &KeepAsk,
    clock: impl Fn() -> i64,
    planned: impl FnOnce(u32),
    committed: impl Fn(),
    mut fetch: impl FnMut(Region, &[Region], &mut Territories, i64) -> Result<Fetched, FetchError>,
) -> KeepReport {
    let Some(plan) = KeepPlan::new(ask.lat, ask.lon, ask.meters) else {
        // The overlay checked the center before it asked.
        planned(0);
        return KeepReport { outcome: KeepOutcome::Kept { cells: 0 }, stored: read_stored(path) };
    };
    let requests = plan.requests(&stored_for(path, plan.keep()), clock());
    planned(u32::try_from(requests.len()).unwrap_or(u32::MAX));
    let tiles: u32 = requests.iter().map(|region| region.tiles()).sum();
    tracing::debug!(regions = requests.len(), tiles, "keeping WDGWars territories for offline use");
    let mut failed = None;
    if !requests.is_empty() {
        match writer(path) {
            Ok(mut territories) => {
                for region in requests {
                    match fetch(region, plan.keep(), &mut territories, clock()) {
                        Ok(fetched) => {
                            tracing::debug!(
                                tiles = fetched.tiles,
                                cells = fetched.cells,
                                decoded = fetched.decoded,
                                waited_ms = millis(fetched.waited),
                                imported_ms = millis(fetched.imported),
                                trimmed_ms = millis(fetched.trimmed),
                                "kept WDGWars territories for offline use"
                            );
                            committed();
                        }
                        Err(error) => {
                            failed = Some(error);
                            break;
                        }
                    }
                }
            }
            Err(error) => failed = Some(error),
        }
    }
    let outcome = match failed {
        None => KeepOutcome::Kept { cells: plan.cells(&stored_for(path, plan.keep())) },
        Some(FetchError::Canceled) => {
            tracing::debug!("keeping WDGWars territories for offline use was canceled");
            KeepOutcome::Canceled
        }
        Some(error) => {
            tracing::warn!(%error, "keeping WDGWars territories for offline use");
            KeepOutcome::Failed(error)
        }
    };
    KeepReport { outcome, stored: read_stored(path) }
}

/// `duration` in milliseconds, to a tenth, as a timing log gives it.
fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 10_000.0).round() / 10.0
}

/// What the whole file at `path` holds: nothing when it is missing or no import has filled it,
/// `None` when it cannot be read, which is logged.
pub(crate) fn read_stored(path: &Path) -> Option<Stored> {
    if !path.exists() {
        return Some(Stored::default());
    }
    match Reader::open(path).and_then(|reader| reader.status()) {
        Ok(status) => Some(status.map_or_else(Stored::default, |status| Stored {
            cells: status.cells,
            oldest: status.oldest,
        })),
        Err(error) => {
            tracing::warn!(%error, "reading what the WDGWars territory cache holds");
            None
        }
    }
}

/// The stored tiles inside `regions`: none when the file is missing or cannot be read, which the
/// next fetch rebuilds.
fn stored_for(path: &Path, regions: &[Region]) -> Vec<Tile> {
    // A micro-degree short of the north and east edges, so a read takes no tile beyond them.
    const SHORT: f64 = 1e-6;
    if !path.exists() {
        return Vec::new();
    }
    let read = Reader::open(path).and_then(|reader| {
        let mut tiles = Vec::new();
        for region in regions {
            let bounds = Bounds::from_degrees(
                f64::from(region.south()),
                f64::from(region.west()),
                f64::from(region.north()) - SHORT,
                f64::from(region.east()) - SHORT,
            );
            if let Some(bounds) = bounds {
                tiles.extend(reader.tiles_in(bounds)?);
            }
        }
        Ok(tiles)
    });
    match read {
        Ok(tiles) => tiles,
        Err(error) => {
            tracing::warn!(%error, "reading the stored WDGWars territories");
            Vec::new()
        }
    }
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
/// view, and gives an empty view. Each read logs its time and counts at `debug`.
pub(crate) fn read_view(
    path: &Path,
    view: Bounds,
    cap: usize,
    merge: bool,
    revision: u64,
    band: TerritoryBand,
) -> TerritoryCells {
    let began = std::time::Instant::now();
    let read_ms = || millis(began.elapsed());
    let empty = TerritoryCells::View(TerritoryView::empty(revision, band));
    let nothing = || {
        tracing::debug!(
            read_ms = read_ms(),
            "read no WDGWars territory cells in view: none stored"
        );
    };
    if !path.exists() {
        nothing();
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
        CellsIn::NoData => {
            nothing();
            return empty;
        }
        CellsIn::OverCap => {
            tracing::debug!(
                read_ms = read_ms(),
                ?band,
                merge,
                cap,
                "read WDGWars territory cells in view: past the cap"
            );
            return too_many(revision);
        }
        CellsIn::View(view) => view,
    };
    let read_ms = read_ms();
    let built = std::time::Instant::now();
    let geojson = geojson::collection(&view);
    let geojson_ms = millis(built.elapsed());
    // At most `cap` runs, far inside a `u32`.
    let runs = u32::try_from(view.runs.len()).unwrap_or(u32::MAX);
    let cells = view.runs.iter().map(|run| u64::from(run.cells)).sum::<u64>();
    let tiles: Vec<StoredTile> = tiles
        .iter()
        .map(|tile| StoredTile {
            south: i32::from(tile.lat),
            west: i32::from(tile.lng),
            fetched_at: tile.fetched_at,
        })
        .collect();
    let step =
        GridStep { lat: degrees(i64::from(view.lat_step)), lng: degrees(i64::from(view.lng_step)) };
    tracing::debug!(
        read_ms,
        geojson_ms,
        geojson_bytes = geojson.len(),
        ?band,
        merge,
        runs,
        cells,
        tiles = tiles.len(),
        "read WDGWars territory cells in view"
    );
    TerritoryCells::View(TerritoryView {
        revision,
        band,
        step: Some(step),
        geojson,
        runs,
        cells,
        tiles,
    })
}

/// The refusal of a view past the cap, read at `revision`.
fn too_many(revision: u64) -> TerritoryCells {
    TerritoryCells::TooMany { revision, line: TextLine::new(words::TERRITORY_TOO_MANY, Tone::Hint) }
}

/// What `stored`, read for `view`, comes to.
fn summary(view: Bounds, stored: &[Tile]) -> ViewSummary {
    let tiles: u32 = Region::covering(view).iter().map(|region| region.tiles()).sum();
    let held = u32::try_from(stored.len()).unwrap_or(u32::MAX);
    ViewSummary { oldest: stored.iter().map(|tile| tile.fetched_at).min(), missing: held < tiles }
}

#[cfg(test)]
mod tests {
    use wartui_app::upload::SiteError;

    use super::*;
    use crate::settings::Temperature;

    /// Meters and Celsius, the units set by default.
    const METRIC: Units = Units { distance: Distance::Meters, temperature: Temperature::Celsius };

    /// A camera over a box near 0° N 0° E at `zoom`.
    fn camera(zoom: f64) -> MapCamera {
        MapCamera { south: 0.2, west: 0.2, north: 0.4, east: 0.4, zoom }
    }

    /// An overlay on, keyed and visible, its camera just rested at zoom 10, where a tap selects.
    fn asking(now: Instant) -> Overlay {
        let mut overlay = Overlay::new(true);
        overlay.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
        overlay.visible(true, now);
        overlay.camera(camera(10.0), now);
        overlay
    }

    fn report(oldest: Option<i64>, missing: bool, outcome: Outcome) -> Report {
        Report { view: Some(ViewSummary { oldest, missing }), outcome, stored: None }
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
        assert_eq!(overlay.model(now, 0, METRIC).state, TerritoryState::Off);
        assert_eq!(overlay.model(now, 0, METRIC).line, None);

        overlay.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
        let needs_key = overlay.model(now, 0, METRIC);
        assert_eq!(needs_key.state, TerritoryState::NeedsKey);
        assert_eq!(needs_key.line, Some(TextLine::new(words::TERRITORY_NEEDS_KEY, Tone::Warning)));

        overlay.key(true, now);
        assert_eq!(overlay.model(now, 0, METRIC).state, TerritoryState::ZoomedOut, "no camera yet");
        overlay.camera(camera(5.9), now);
        assert_eq!(overlay.model(now, 0, METRIC).state, TerritoryState::ZoomedOut);
        assert_eq!(overlay.model(now, 0, METRIC).draw_zoom, 6.0);

        // Hidden, a view never stored cannot be asked for.
        overlay.camera(camera(8.0), now);
        read(&mut overlay, None, true);
        assert_eq!(overlay.model(now, 0, METRIC).state, TerritoryState::PartlyMissing);

        // Visible, the plan is pending.
        assert_eq!(overlay.visible(true, now).map(|_| ()), Some(()));
        assert_eq!(overlay.model(now, 0, METRIC).state, TerritoryState::Fetching);
        overlay.fetching();
        assert_eq!(overlay.model(now, 0, METRIC).state, TerritoryState::Fetching);

        let ready = report(Some(0), false, Outcome::Fetched);
        assert!(overlay.reported(ready, now).is_some(), "a commit plans again at once");
        assert_eq!(overlay.model(now, 0, METRIC).state, TerritoryState::Ready);
        assert_eq!(overlay.model(now, 0, METRIC).line, None);
    }

    #[test]
    fn territory_state_reads_partly_missing_when_a_failure_holds() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let _ask = overlay.due(now + SETTLE).expect("a plan");
        overlay.fetching();

        let failed = report(None, true, Outcome::Failed(FetchError::RegionTooLarge));
        assert!(overlay.reported(failed, now).is_none(), "held");
        let model = overlay.model(now, 0, METRIC);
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
        assert_eq!(overlay.model(now, 3600, METRIC).state, TerritoryState::Ready);

        // Two degrees east: another tile, never read.
        overlay.camera(MapCamera { south: 0.2, west: 2.2, north: 0.4, east: 2.4, zoom: 8.0 }, now);
        let model = overlay.model(now, 3600, METRIC);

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
        let model = overlay.model(now, 3600, METRIC);

        assert_eq!(model.state, TerritoryState::Ready);
        assert_eq!(model.age, Some(TextLine::new("1 h old", Tone::Hint)));
    }

    #[test]
    fn territory_age_warns_when_oldest_tile_is_past_the_setting() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let three_hours = 3 * 3600;
        read(&mut overlay, Some(0), false);

        let fresh = overlay.model(now, three_hours - 1, METRIC).age.expect("an age");
        assert_eq!(fresh, TextLine::new("2 h old", Tone::Hint));
        let past = overlay.model(now, three_hours, METRIC).age.expect("an age");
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
    fn territory_keep_words_cells_progress_and_store_when_each_count() {
        assert_eq!(words::keep_kept(12_345, "80 km"), "refreshed 12,345 cells within 80 km");
        assert_eq!(words::keep_kept(1, "50 mi"), "refreshed 1 cell within 50 mi");
        assert_eq!(words::keep_kept(0, "50 mi"), "refreshed 0 cells within 50 mi");
        assert_eq!(words::keep_progress(2, 5), "2 of 5");
        assert_eq!(
            words::territory_stored(12_345, Some(3 * 3600)),
            "12,345 cells stored, the oldest 3 h old"
        );
        assert_eq!(
            words::territory_stored(1, Some(30)),
            "1 cell stored, the oldest under a minute old"
        );
        assert_eq!(words::territory_stored(0, None), "no WDGWars territories stored");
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
    fn territory_band_reads_each_band_when_zoom_crosses_published_boundaries() {
        // The site sends no cells below `MIN_ZOOM`, and merging starts no sooner than drawing.
        const { assert!(DRAW_ZOOM >= MIN_ZOOM) };
        const { assert!(MERGE_ZOOM >= DRAW_ZOOM) };
        // A tap selects only a cell that is drawn.
        const { assert!(TAP_ZOOM >= DRAW_ZOOM) };
        // A tap selects one cell, so it acts only where every cell is drawn alone.
        const { assert!(TAP_ZOOM >= MERGE_ZOOM) };
        let cases = [
            (5.99, TerritoryBand::Hidden),
            (6.0, TerritoryBand::Merged),
            (7.49, TerritoryBand::Merged),
            (7.5, TerritoryBand::Cells),
            (20.0, TerritoryBand::Cells),
        ];
        for (zoom, expected) in cases {
            assert_eq!(band(zoom), expected, "{zoom}");
        }
    }

    #[test]
    fn territory_draw_zoom_holds_benched_value() {
        // `docs/territory-findings.md` § "The overlay on a phone".
        assert_eq!(DRAW_ZOOM, 6.0);
    }

    #[test]
    fn territory_merge_zoom_holds_benched_value() {
        // `docs/territory-findings.md` § "The overlay on a phone".
        assert_eq!(MERGE_ZOOM, 7.5);
    }

    #[test]
    fn territory_tap_zoom_holds_benched_value() {
        // `docs/territory-findings.md` § "The overlay on a phone".
        assert_eq!(TAP_ZOOM, 9.0);
    }

    #[test]
    fn territory_cell_cap_holds_benched_value() {
        // `docs/territory-findings.md` § "The overlay on a phone": at least 1.25 times the densest
        // padded view benched at zoom 6, 40,556 cells.
        assert_eq!(CELL_CAP, 60_000);
    }

    #[test]
    fn territory_taps_at_reads_false_when_zoom_is_below_tap_boundary() {
        let cases = [(7.99, false), (8.0, true), (12.0, true)];
        for (zoom, expected) in cases {
            assert_eq!(taps_at(zoom, 8.0), expected, "{zoom}");
        }
        for zoom in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!taps_at(zoom, 8.0), "{zoom}");
        }
    }

    #[test]
    fn territory_taps_at_reads_true_from_published_tap_zoom() {
        assert!(!taps_at(8.99, TAP_ZOOM));
        assert!(taps_at(9.0, TAP_ZOOM));
    }

    #[test]
    fn territory_model_publishes_tap_zoom_when_read() {
        let now = Instant::now();
        let model = asking(now).model(now, 0, METRIC);
        assert_eq!(model.tap_zoom, TAP_ZOOM);
    }

    #[test]
    fn territory_ignores_tap_when_camera_is_below_tap_zoom() {
        let now = Instant::now();
        let mut overlay = asking(now);
        overlay.camera(camera(TAP_ZOOM - 0.01), now);
        assert!(overlay.tap(0.51, 0.51).is_none());
    }

    #[test]
    fn territory_clears_selection_when_tapped_between_draw_and_tap_zoom() {
        // A cell selected closer in stays when the camera zooms out to where taps select
        // nothing, and a tap anywhere there puts it away.
        let now = Instant::now();
        let mut overlay = asking(now);
        let pick = tapped(&mut overlay);
        assert!(overlay.picked(pick, Some(held(3))).is_none());
        overlay.camera(camera(TAP_ZOOM - 0.01), now);
        assert!(overlay.model(now, 0, METRIC).selected.is_some());

        assert!(overlay.tap(1.5, 1.5).is_none());
        assert_eq!(overlay.model(now, 0, METRIC).selected, None);
    }

    #[test]
    fn territory_drops_pick_when_tapped_between_draw_and_tap_zoom() {
        // A read in flight when the operator zooms out and taps applies nothing on its answer.
        let now = Instant::now();
        let mut overlay = asking(now);
        let pick = tapped(&mut overlay);
        overlay.camera(camera(TAP_ZOOM - 0.01), now);
        assert!(overlay.tap(1.5, 1.5).is_none());
        assert!(overlay.picked(pick, Some(held(3))).is_none());
        assert_eq!(overlay.model(now, 0, METRIC).selected, None);
    }

    #[test]
    fn territory_clears_selection_when_camera_rests_below_draw_zoom() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let pick = tapped(&mut overlay);
        assert!(overlay.picked(pick, Some(held(3))).is_none());
        assert!(overlay.model(now, 0, METRIC).selected.is_some());

        overlay.camera(camera(DRAW_ZOOM - 0.01), now);
        assert_eq!(overlay.model(now, 0, METRIC).selected, None);

        // A read in flight as the camera goes below applies nothing when it answers.
        overlay.camera(camera(10.0), now);
        let pick = tapped(&mut overlay);
        overlay.camera(camera(DRAW_ZOOM - 0.01), now);
        assert!(overlay.picked(pick, Some(held(4))).is_none());
        assert_eq!(overlay.model(now, 0, METRIC).selected, None);
    }

    #[test]
    fn territory_keeps_selection_when_camera_rests_at_draw_zoom() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let pick = tapped(&mut overlay);
        assert!(overlay.picked(pick, Some(held(3))).is_none());

        overlay.camera(camera(DRAW_ZOOM), now);
        let selected = overlay.model(now, 0, METRIC).selected.expect("a cell");
        assert_eq!(selected.count, 3);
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
        assert_eq!(overlay.model(now, 0, METRIC).selected, None, "the first read is stale");
        assert!(overlay.picked(second, Some(held(4))).is_none());
        let selected = overlay.model(now, 0, METRIC).selected.expect("a cell");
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
        assert_eq!(overlay.model(now, 0, METRIC).selected, None, "nothing applied");
        assert_eq!((again.lat, again.lon), (0.51, 0.51));
        assert!(overlay.repick().is_none(), "a read is in flight");
        assert!(overlay.picked(again, Some(held(5))).is_none());
        assert_eq!(overlay.model(now, 0, METRIC).selected.map(|cell| cell.count), Some(5));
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
        assert_eq!(overlay.model(now, 0, METRIC).selected, None, "the commit dropped the cell");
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
        let line = TextLine::new("too many WDGWars territories in view: zoom in", Tone::Hint);
        assert_eq!(refused, TerritoryCells::TooMany { revision: 3, line });
        let TerritoryCells::View(read) = read_view(&path, view, 6, false, 3, TerritoryBand::Cells)
        else {
            panic!("a view at the cap");
        };
        assert_eq!((read.runs, read.cells), (6, 6));
        assert_eq!(read.step, Some(GridStep { lat: 0.02, lng: 0.02 }));
        assert_eq!(read.tiles, [StoredTile { south: 0, west: 0, fetched_at: 1_767_225_600 }]);
        let TerritoryCells::View(merged) =
            read_view(&path, view, 6, true, 3, TerritoryBand::Merged)
        else {
            panic!("a view at the cap");
        };
        assert_eq!((merged.runs, merged.cells), (2, 6));
        assert_eq!(
            polygons(&merged.geojson),
            [
                (vec![(0.5, 0.5), (0.56, 0.5), (0.56, 0.52), (0.5, 0.52), (0.5, 0.5)], "#123456"),
                (
                    vec![(0.5, 0.52), (0.56, 0.52), (0.56, 0.54), (0.5, 0.54), (0.5, 0.52)],
                    "#123456"
                ),
            ]
            .map(|(ring, color)| (ring, color.to_owned()))
        );
    }

    #[test]
    fn territory_read_view_reads_empty_without_step_when_file_is_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let view = Bounds::from_degrees(0.2, 0.2, 0.8, 0.8).expect("a box");
        let read = read_view(&dir.path().join("none.db"), view, 5, false, 2, TerritoryBand::Cells);
        assert_eq!(read, TerritoryCells::View(TerritoryView::empty(2, TerritoryBand::Cells)));
    }

    #[test]
    fn territory_view_holds_empty_collection_when_empty() {
        // The text a front end compares against to draw nothing.
        let view = TerritoryView::empty(0, TerritoryBand::Cells);
        assert_eq!(view.geojson, r#"{"type":"FeatureCollection","features":[]}"#);
        assert_eq!((view.runs, view.cells), (0, 0));
    }

    /// The step every synthetic file holds: 0.02°.
    const STEP: i32 = 20_000;

    /// A file at `path` whose `region` holds `cells`, each `(lat, lng, gang)` in micro-degrees, of
    /// gangs `(id, 0xRRGGBB)`, on a 0.02° grid.
    fn holding(path: &Path, region: Region, gangs: &[(u32, u32)], cells: &[(i32, i32, u32)]) {
        use wartui_core::territory::{Cell, Color, Gang, Grid};

        let mut territories = Territories::open(path).expect("the cache opens");
        let mut import = territories.import(region).expect("an import");
        for &(id, rgb) in gangs {
            let color = Color::from_hex(&format!("#{rgb:06x}")).expect("a color");
            let gang = Gang { id, name: format!("Synthetic Gang {id}"), color, logo: None };
            import.gang(&gang).expect("a gang");
        }
        for &(lat, lng, gang) in cells {
            let cell = Cell { lat, lng, gang, count: 1, users: 1, user_id: 2, relay: 0, towers: 0 };
            assert!(import.cell(&cell).expect("a cell"));
        }
        let grid = Grid {
            through: "2026-01-01 00:00:00".to_owned(),
            fetched_at: 1_767_225_600,
            lat_step: STEP,
            lng_step: STEP,
        };
        import.finish(&grid).expect("the import commits");
    }

    /// The GeoJSON `read_view` gives for `cells` of `gangs` held in `region`, read over the whole
    /// region with merging on.
    fn text_of(region: Region, gangs: &[(u32, u32)], cells: &[(i32, i32, u32)]) -> String {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("territories.db");
        holding(&path, region, gangs, cells);
        let view = Bounds::from_degrees(-2.0, -2.0, 2.0, 2.0).expect("a box");
        match read_view(&path, view, CELL_CAP, true, 0, TerritoryBand::Merged) {
            TerritoryCells::View(view) => view.geojson,
            other => panic!("a view, not {other:?}"),
        }
    }

    /// `text`'s polygons, each its ring as `(lon, lat)` and its color, parsed as JSON.
    fn polygons(text: &str) -> Vec<(Vec<(f64, f64)>, String)> {
        let json: serde_json::Value = serde_json::from_str(text).expect("valid JSON");
        assert_eq!(json["type"], "FeatureCollection");
        let features = json["features"].as_array().expect("features");
        features
            .iter()
            .map(|feature| {
                assert_eq!(feature["type"], "Feature");
                assert_eq!(feature["geometry"]["type"], "Polygon");
                let rings = feature["geometry"]["coordinates"].as_array().expect("rings");
                assert_eq!(rings.len(), 1, "one ring");
                let ring = rings[0]
                    .as_array()
                    .expect("a ring")
                    .iter()
                    .map(|at| {
                        let lon = at[0].as_f64().expect("a longitude");
                        let lat = at[1].as_f64().expect("a latitude");
                        (lon, lat)
                    })
                    .collect();
                let color = feature["properties"]["color"].as_str().expect("a color").to_owned();
                (ring, color)
            })
            .collect()
    }

    /// One feature's text: a ring from `[w,s]` round to it, in `color`.
    fn feature(w: &str, s: &str, e: &str, n: &str, color: &str) -> String {
        format!(
            r#"{{"type":"Feature","geometry":{{"type":"Polygon","coordinates":[[[{w},{s}],[{e},{s}],[{e},{n}],[{w},{n}],[{w},{s}]]]}},"properties":{{"color":"{color}"}}}}"#
        )
    }

    /// `features` as a collection's text.
    fn collection_of(features: &[String]) -> String {
        format!(r#"{{"type":"FeatureCollection","features":[{}]}}"#, features.join(","))
    }

    #[test]
    fn territory_read_view_writes_one_polygon_when_one_cell_is_held() {
        let text = text_of(home(), &[(7, 0x12_3456)], &[(500_000, 500_000, 7)]);
        let expected = feature("0.5", "0.5", "0.52", "0.52", "#123456");
        assert_eq!(text, collection_of(&[expected]));
    }

    #[test]
    fn territory_read_view_writes_one_polygon_three_steps_wide_when_three_cells_run() {
        let cells = [(500_000, 500_000, 7), (500_000, 520_000, 7), (500_000, 540_000, 7)];
        let text = text_of(home(), &[(7, 0x12_3456)], &cells);
        let expected = feature("0.5", "0.5", "0.56", "0.52", "#123456");
        assert_eq!(text, collection_of(&[expected]));
    }

    #[test]
    fn territory_read_view_writes_a_polygon_per_gang_when_two_gangs_adjoin() {
        let gangs = [(7, 0x12_3456), (8, 0xab_cdef)];
        let text = text_of(home(), &gangs, &[(500_000, 500_000, 7), (500_000, 520_000, 8)]);
        let expected = [
            feature("0.5", "0.5", "0.52", "0.52", "#123456"),
            feature("0.52", "0.5", "0.54", "0.52", "#abcdef"),
        ];
        assert_eq!(text, collection_of(&expected));
    }

    #[test]
    fn territory_read_view_writes_signs_when_cell_is_south_and_west() {
        let region = Region::new(-1, -2, 0, -1).expect("a region");
        let text = text_of(region, &[(7, 0x12_3456)], &[(-500_000, -1_520_000, 7)]);
        let expected = feature("-1.52", "-0.5", "-1.5", "-0.48", "#123456");
        assert_eq!(text, collection_of(&[expected]));
    }

    #[test]
    fn territory_read_view_writes_whole_degrees_without_fraction_when_edges_land_on_them() {
        let region = Region::new(0, 1, 1, 2).expect("a region");
        let text = text_of(region, &[(7, 0x12_3456)], &[(980_000, 1_980_000, 7)]);
        let expected = feature("1.98", "0.98", "2", "1", "#123456");
        assert_eq!(text, collection_of(&[expected]));
    }

    #[test]
    fn territory_read_view_pads_color_when_it_has_leading_zeros() {
        let text = text_of(home(), &[(7, 0x00_000a)], &[(500_000, 500_000, 7)]);
        let expected = feature("0.5", "0.5", "0.52", "0.52", "#00000a");
        assert_eq!(text, collection_of(&[expected]));
    }

    #[test]
    fn territory_read_view_writes_edges_matching_cell_layout_when_parsed() {
        // A run, a lone cell and a cell south-west of 0°: each ring is where `degrees` puts the
        // cell's corners, as the tapped cell reads them.
        let cells = [
            (-20_000, -20_000, 7),
            (0, 980_000, 8),
            (400_000, 120_000, 7),
            (400_000, 140_000, 7),
            (400_000, 160_000, 7),
        ];
        let region = Region::new(-1, -1, 1, 1).expect("a region");
        let text = text_of(region, &[(7, 0x12_3456), (8, 0x00_00ff)], &cells);

        let corner = |lat: i32, lng: i32, wide: i32| {
            let (s, w) = (i64::from(lat), i64::from(lng));
            let (n, e) = (s + i64::from(STEP), w + i64::from(wide * STEP));
            let at = |lng: i64, lat: i64| (degrees(lng), degrees(lat));
            vec![at(w, s), at(e, s), at(e, n), at(w, n), at(w, s)]
        };
        let expected = [
            (corner(-20_000, -20_000, 1), "#123456"),
            (corner(0, 980_000, 1), "#0000ff"),
            (corner(400_000, 120_000, 3), "#123456"),
        ];
        let read = polygons(&text);
        assert_eq!(read.len(), expected.len());
        for ((ring, color), (want, want_color)) in read.iter().zip(&expected) {
            assert_eq!(color, want_color);
            assert_eq!(ring.len(), want.len());
            for (&(lon, lat), &(want_lon, want_lat)) in ring.iter().zip(want) {
                assert!((lon - want_lon).abs() < 1e-9, "{lon} against {want_lon}");
                assert!((lat - want_lat).abs() < 1e-9, "{lat} against {want_lat}");
            }
        }
    }

    /// The tile at 0° N 0° E.
    fn home() -> Region {
        Region::new(0, 0, 1, 1).expect("a region")
    }

    /// A synthetic point in open ocean, near 0° N 30° W.
    const HERE: (f64, f64) = (0.5, -30.5);

    /// Words a stack might use, to prove none reaches a line.
    const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

    /// The keep's report: `outcome`, the file read as holding nothing.
    /// The view's ask in `job`.
    fn view_ask(job: Option<Job>) -> Ask {
        match job {
            Some(Job::View(ask)) => ask,
            _ => panic!("no view's job"),
        }
    }

    #[test]
    fn territory_ask_carries_the_rest_when_camera_rests_and_settle_passes() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let rest = now + Duration::from_secs(3);
        overlay.camera(camera(9.0), rest);
        assert!(overlay.due(rest + SETTLE - Duration::from_millis(1)).is_none());
        let ask = view_ask(overlay.due(rest + SETTLE));
        assert_eq!((ask.cause, ask.since), (Cause::Rest, rest));
    }

    #[test]
    fn territory_ask_keeps_the_first_rest_when_replanned_after_a_commit() {
        let now = Instant::now();
        let mut overlay = asking(now);
        view_ask(overlay.due(now + SETTLE));
        // The view needs another region: the commit plans again at once, for the same rest.
        let committed = now + Duration::from_secs(5);
        let ask = view_ask(overlay.reported(report(Some(0), true, Outcome::Fetched), committed));
        assert_eq!((ask.cause, ask.since), (Cause::Rest, now));
    }

    #[test]
    fn territory_ask_reads_replan_when_planned_again_after_nothing_due() {
        let now = Instant::now();
        let mut overlay = asking(now);
        view_ask(overlay.due(now + SETTLE));
        let ended = now + Duration::from_secs(2);
        assert!(overlay.reported(report(Some(0), false, Outcome::NothingDue), ended).is_none());
        let planned = ended + REPLAN_EVERY;
        let ask = view_ask(overlay.due(planned));
        assert_eq!((ask.cause, ask.since), (Cause::Replan, planned));
    }

    /// What a fetch of `region` that stored nothing reports.
    fn fetched(region: Region) -> Fetched {
        Fetched {
            tiles: region.tiles(),
            cells: 0,
            skipped: 0,
            decoded: 0,
            waited: Duration::ZERO,
            imported: Duration::ZERO,
            trimmed: Duration::ZERO,
        }
    }

    fn kept(outcome: KeepOutcome) -> KeepReport {
        KeepReport { outcome, stored: Some(Stored::default()) }
    }

    /// Whether `job` is a view's.
    fn is_view(job: Option<&Job>) -> bool {
        matches!(job, Some(Job::View(_)))
    }

    /// Whether `job` is a keep's.
    fn is_keep(job: Option<&Job>) -> bool {
        matches!(job, Some(Job::Keep(_)))
    }

    /// An overlay on and keyed, hidden, with a keep of 80 km running.
    fn keeping(now: Instant) -> Overlay {
        let mut overlay = Overlay::new(true);
        overlay.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
        let job = overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now);
        assert!(is_keep(job.as_ref()), "the slot is free");
        overlay
    }

    #[test]
    fn keep_radius_meters_match_words_when_each_unit() {
        let cases = [
            (KeepRadius::Small, Distance::Feet, 80_467.2, "50 mi"),
            (KeepRadius::Medium, Distance::Feet, 160_934.4, "100 mi"),
            (KeepRadius::Large, Distance::Feet, 402_336.0, "250 mi"),
            (KeepRadius::Small, Distance::Meters, 80_000.0, "80 km"),
            (KeepRadius::Medium, Distance::Meters, 160_000.0, "160 km"),
            (KeepRadius::Large, Distance::Meters, 400_000.0, "400 km"),
        ];
        for (radius, distance, meters, words) in cases {
            assert!((radius.meters(distance) - meters).abs() < 1e-6, "{radius:?} {distance:?}");
            assert_eq!(words::keep_radius(radius, distance), words);
        }
        let feet = Units { distance: Distance::Feet, ..METRIC };
        let labels: Vec<String> = Overlay::new(false)
            .model(Instant::now(), 0, feet)
            .keep_radii
            .into_iter()
            .map(|choice| choice.label)
            .collect();
        assert_eq!(labels, ["50 mi", "100 mi", "250 mi"]);
    }

    #[test]
    fn territory_keep_waits_for_view_job_and_view_plans_after_keep() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let view = overlay.due(now + SETTLE);
        assert!(is_view(view.as_ref()));

        assert!(overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());
        let waiting = overlay.model(now, 0, METRIC).keep_progress.expect("waiting");
        assert_eq!((waiting.on, waiting.of, waiting.line.as_str()), (0, 0, "starting"));

        // The view's commit hands the slot to the keep, before its own next plan.
        let next = overlay.reported(report(Some(0), false, Outcome::Fetched), now);
        assert!(is_keep(next.as_ref()));
        assert!(overlay.due(now + REPLAN_EVERY).is_none(), "the view waits for the keep");
        assert_eq!(overlay.wake_at(), None);

        overlay.keep_planned(3);
        assert_eq!(overlay.model(now, 0, METRIC).keep_progress.map(|p| p.line).unwrap(), "1 of 3");
        assert!(overlay.keep_committed().is_none(), "nothing selected");
        let progress = overlay.model(now, 0, METRIC).keep_progress.expect("running");
        assert_eq!((progress.on, progress.of, progress.line.as_str()), (2, 3, "2 of 3"));
        assert_eq!(overlay.model(now, 0, METRIC).revision, 2, "each commit moves it");

        let stored = Stored { cells: 1_234, oldest: Some(0) };
        let report =
            KeepReport { outcome: KeepOutcome::Kept { cells: 1_234 }, stored: Some(stored) };
        let next = overlay.keep_reported(report, now);
        assert!(is_view(next.as_ref()), "the view plans again at once");
        let model = overlay.model(now, 3 * 3600, METRIC);
        assert_eq!(model.keep_progress, None);
        assert_eq!(
            model.keep_told,
            Some(TextLine::new("refreshed 1,234 cells within 80 km", Tone::Ok))
        );
        assert_eq!(
            model.stored,
            Some(TextLine::new("1,234 cells stored, the oldest 3 h old", Tone::Hint))
        );
    }

    #[test]
    fn territory_keep_runs_when_map_hidden_and_no_camera() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        assert!(overlay.due(now).is_none(), "the keep holds the slot");
        overlay.keep_planned(0);
        assert_eq!(
            overlay.model(now, 0, METRIC).keep_progress.map(|p| p.line).unwrap(),
            "starting"
        );
        assert!(overlay.keep_reported(kept(KeepOutcome::Kept { cells: 0 }), now).is_none());
        assert_eq!(
            overlay.model(now, 0, METRIC).stored,
            Some(TextLine::new("no WDGWars territories stored", Tone::Hint))
        );
    }

    #[test]
    fn territory_keep_asks_nothing_when_overlay_off_no_key_or_a_keep_runs() {
        let now = Instant::now();
        let mut off = Overlay::new(true);
        assert!(off.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());
        let mut keyless = Overlay::new(false);
        keyless.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
        assert!(keyless.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());
        assert_eq!(keyless.model(now, 0, METRIC).keep_progress, None);

        let mut overlay = keeping(now);
        assert!(overlay.keep(KeepRadius::Large, Some(HERE), Distance::Meters, now).is_none());
    }

    /// An overlay on and keyed, hidden, with a keep of 80 km asked for at `now` with no position.
    fn locating(now: Instant) -> Overlay {
        let mut overlay = Overlay::new(true);
        overlay.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
        assert!(overlay.keep(KeepRadius::Small, None, Distance::Meters, now).is_none());
        overlay
    }

    #[test]
    fn territory_keep_waits_for_position_when_here_is_none_or_off_globe() {
        let now = Instant::now();
        for here in [None, Some((f64::NAN, 0.0)), Some((91.0, 0.0))] {
            let mut overlay = Overlay::new(true);
            overlay.prefs(TerritoryPrefs { shown: true, ..TerritoryPrefs::default() }, now);
            assert!(overlay.keep(KeepRadius::Small, here, Distance::Meters, now).is_none());

            let model = overlay.model(now, 0, METRIC);
            let progress = model.keep_progress.expect("waiting");
            assert_eq!(
                (progress.on, progress.of, progress.line.as_str()),
                (0, 0, "waiting for a position")
            );
            assert_eq!(model.keep_told, None);
            assert!(overlay.locating());
        }
    }

    #[test]
    fn territory_keep_starts_around_position_when_located_gets_one() {
        let now = Instant::now();
        let mut overlay = locating(now);
        assert!(overlay.located(None, None, now + Duration::from_secs(5)).is_none());

        let job = overlay.located(Some(HERE), None, now + Duration::from_secs(6));
        let Some(Job::Keep(ask)) = job else { panic!("the keep starts") };
        assert_eq!((ask.lat, ask.lon, ask.meters), (HERE.0, HERE.1, 80_000.0));
        assert!(!overlay.locating());
        let progress = overlay.model(now, 0, METRIC).keep_progress.expect("running");
        assert_eq!(progress.line, "starting");
        // It ends as any keep, worded with its radius.
        overlay.keep_reported(kept(KeepOutcome::Kept { cells: 3 }), now);
        let told = overlay.model(now, 0, METRIC).keep_told.expect("how it ended");
        assert_eq!(told, TextLine::new("refreshed 3 cells within 80 km", Tone::Ok));
    }

    #[test]
    fn territory_keep_waits_for_view_job_when_located_while_one_runs() {
        let now = Instant::now();
        let mut overlay = asking(now);
        assert!(overlay.keep(KeepRadius::Small, None, Distance::Meters, now).is_none());
        // Waiting for a position holds no slot: the view still plans.
        let view = overlay.due(now + SETTLE);
        assert!(is_view(view.as_ref()));

        assert!(overlay.located(Some(HERE), None, now + SETTLE).is_none(), "the slot is held");
        let progress = overlay.model(now, 0, METRIC).keep_progress.expect("waiting");
        assert_eq!(progress.line, "starting");
        let next = overlay.reported(report(Some(0), false, Outcome::Fetched), now);
        assert!(is_keep(next.as_ref()));
    }

    #[test]
    fn territory_keep_words_loss_when_waiting_for_position() {
        let now = Instant::now();
        let mut overlay = locating(now);
        overlay.located(None, Some(FeedLoss::Disabled), now + Duration::from_secs(1));
        let progress = overlay.model(now, 0, METRIC).keep_progress.expect("waiting");
        assert_eq!(progress.line, "waiting for a position: the phone's location is off");

        overlay.located(None, None, now + Duration::from_secs(2));
        let progress = overlay.model(now, 0, METRIC).keep_progress.expect("waiting");
        assert_eq!(progress.line, "waiting for a position");
    }

    #[test]
    fn territory_keep_ends_with_no_position_when_locate_for_passes() {
        let now = Instant::now();
        let mut overlay = locating(now);
        let before = now + KEEP_LOCATE_FOR - Duration::from_millis(1);
        assert!(overlay.located(None, None, before).is_none());
        assert!(overlay.locating(), "it still waits one tick before");

        assert!(overlay.located(None, None, now + KEEP_LOCATE_FOR).is_none());
        let model = overlay.model(now, 0, METRIC);
        assert_eq!(model.keep_progress, None);
        assert_eq!(
            model.keep_told,
            Some(TextLine::new(
                "no position within 2 minutes to refresh the territories around; try again under \
                 open sky",
                Tone::Warning
            ))
        );
        assert!(!overlay.locating());
        // The line names the wait.
        assert_eq!(KEEP_LOCATE_FOR, Duration::from_secs(2 * 60));
    }

    #[test]
    fn territory_keep_reads_canceled_when_canceled_while_waiting_for_position() {
        let now = Instant::now();
        let mut overlay = locating(now);
        overlay.cancel_keep();

        let model = overlay.model(now, 0, METRIC);
        assert_eq!(model.keep_progress, None);
        assert_eq!(model.keep_told, Some(TextLine::new(words::KEEP_CANCELED, Tone::Hint)));
        assert!(!overlay.locating());
        assert!(overlay.located(Some(HERE), None, now).is_none(), "no keep starts");
    }

    #[test]
    fn territory_keep_ignores_second_press_when_waiting_for_position() {
        let now = Instant::now();
        let mut overlay = locating(now);
        let later = now + Duration::from_secs(30);
        assert!(overlay.keep(KeepRadius::Large, Some(HERE), Distance::Feet, later).is_none());
        assert!(overlay.locating(), "still waiting");

        // The first press's radius and start stand.
        let Some(Job::Keep(ask)) = overlay.located(Some(HERE), None, later) else {
            panic!("the keep starts")
        };
        assert_eq!(ask.meters, 80_000.0);
    }

    #[test]
    fn territory_keep_ends_waiting_for_position_when_overlay_off_or_key_changes() {
        let now = Instant::now();
        let mut overlay = locating(now);
        overlay.prefs(TerritoryPrefs::default(), now);
        let model = overlay.model(now, 0, METRIC);
        assert_eq!((model.keep_progress, model.keep_told), (None, None));
        assert!(!overlay.locating());

        let mut overlay = locating(now);
        overlay.key(true, now);
        let model = overlay.model(now, 0, METRIC);
        assert_eq!(model.keep_progress, None);
        assert_eq!(model.keep_told, Some(TextLine::new(words::KEEP_CANCELED, Tone::Hint)));
        assert!(!overlay.locating());
    }

    #[test]
    fn territory_keep_waits_for_position_behind_canceled_keep_when_pressed_with_none() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        overlay.cancel_keep();
        assert!(overlay.keep(KeepRadius::Small, None, Distance::Meters, now).is_none());
        assert!(overlay.locating());
        let progress = overlay.model(now, 0, METRIC).keep_progress.expect("waiting");
        assert_eq!(progress.line, "waiting for a position");

        // The canceled job reports: it waits on for a position, and a view may plan meanwhile.
        assert!(overlay.keep_reported(kept(KeepOutcome::Canceled), now).is_none());
        assert!(overlay.locating());
        assert_eq!(overlay.model(now, 0, METRIC).keep_told, None, "its ending is not told");
        let job = overlay.located(Some(HERE), None, now);
        assert!(is_keep(job.as_ref()));
    }

    #[test]
    fn territory_keep_reads_canceled_at_once_when_canceled_while_waiting() {
        let now = Instant::now();
        let mut overlay = asking(now);
        let _view = overlay.due(now + SETTLE).expect("a plan");
        assert!(overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());

        overlay.cancel_keep();
        let model = overlay.model(now, 0, METRIC);
        assert_eq!(model.keep_progress, None);
        assert_eq!(
            model.keep_told,
            Some(TextLine::new(
                "refreshing the territories for offline use was canceled",
                Tone::Hint
            ))
        );
        let next = overlay.reported(report(Some(0), false, Outcome::Fetched), now);
        assert!(is_view(next.as_ref()), "no keep starts");
    }

    #[test]
    fn territory_keep_reads_canceled_when_running_keep_is_canceled_and_its_fetch_fails() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        overlay.keep_planned(2);
        overlay.cancel_keep();
        assert_eq!(overlay.model(now, 0, METRIC).keep_progress, None, "it reads as ended");

        let refused = FetchError::Site(SiteError::CredentialsRejected { reason: None });
        overlay.keep_reported(kept(KeepOutcome::Failed(refused)), now);

        let told = overlay.model(now, 0, METRIC).keep_told.expect("how it ended");
        assert_eq!(told, TextLine::new(words::KEEP_CANCELED, Tone::Hint));
    }

    #[test]
    fn territory_keep_starts_new_keep_when_asked_while_canceled_one_ends() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        overlay.keep_planned(3);
        overlay.cancel_keep();
        assert_eq!(overlay.model(now, 0, METRIC).keep_progress, None, "it reads as ended");

        // The canceled job still holds the slot: the press is queued, and a later one replaces it.
        assert!(overlay.keep(KeepRadius::Large, Some(HERE), Distance::Meters, now).is_none());
        assert!(overlay.keep(KeepRadius::Medium, Some(HERE), Distance::Meters, now).is_none());
        let model = overlay.model(now, 0, METRIC);
        let waiting = model.keep_progress.expect("waiting");
        assert_eq!((waiting.on, waiting.of, waiting.line.as_str()), (0, 0, "starting"));
        assert_eq!(model.keep_told, None);
        // A key change keeps it, to run with the new key.
        assert!(overlay.key(true, now).is_none());
        assert!(overlay.model(now, 0, METRIC).keep_progress.is_some());

        let refused = FetchError::Site(SiteError::CredentialsRejected { reason: None });
        let next = overlay.keep_reported(kept(KeepOutcome::Failed(refused)), now);
        let Some(Job::Keep(ask)) = next else { panic!("the queued keep starts") };
        assert_eq!(ask.meters, 160_000.0, "the later press");
        let model = overlay.model(now, 0, METRIC);
        assert_eq!(model.keep_told, None, "the canceled keep's ending is not told");
        assert_eq!(model.keep_progress.map(|p| p.line), Some("starting".to_owned()));

        // A keep that runs, not canceled, still ignores a press.
        assert!(overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());
        overlay.keep_reported(kept(KeepOutcome::Kept { cells: 5 }), now);
        let told = overlay.model(now, 0, METRIC).keep_told.expect("how it ended");
        assert_eq!(told, TextLine::new("refreshed 5 cells within 160 km", Tone::Ok));
    }

    #[test]
    fn territory_keep_drops_queued_keep_when_canceled_again() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        overlay.cancel_keep();
        assert!(overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());

        overlay.cancel_keep();
        let model = overlay.model(now, 0, METRIC);
        assert_eq!(model.keep_progress, None);
        assert_eq!(model.keep_told, Some(TextLine::new(words::KEEP_CANCELED, Tone::Hint)));
        assert!(overlay.keep_reported(kept(KeepOutcome::Canceled), now).is_none(), "none starts");
        let told = overlay.model(now, 0, METRIC).keep_told.expect("how it ended");
        assert_eq!(told, TextLine::new(words::KEEP_CANCELED, Tone::Hint));

        // Turned off, the queued keep is dropped and nothing is told.
        let mut overlay = keeping(now);
        overlay.cancel_keep();
        assert!(overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());
        overlay.prefs(TerritoryPrefs::default(), now);
        assert_eq!(overlay.model(now, 0, METRIC).keep_progress, None);
        assert!(overlay.keep_reported(kept(KeepOutcome::Canceled), now).is_none(), "none starts");
        assert_eq!(overlay.model(now, 0, METRIC).keep_told, None);
        let on = TerritoryPrefs { shown: true, ..TerritoryPrefs::default() };
        assert!(overlay.prefs(on, now).is_none(), "none starts when turned on again");

        // The key cleared, it is dropped and reads as canceled.
        let mut overlay = keeping(now);
        overlay.cancel_keep();
        assert!(overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());
        overlay.key(false, now);
        assert_eq!(overlay.model(now, 0, METRIC).keep_progress, None);
        assert!(overlay.keep_reported(kept(KeepOutcome::Canceled), now).is_none(), "none starts");
    }

    #[test]
    fn territory_keep_reads_canceled_when_key_changes_during_it() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        assert!(overlay.key(true, now).is_none(), "the canceled keep still holds the slot");
        let refused = FetchError::Site(SiteError::CredentialsRejected { reason: None });
        overlay.keep_reported(kept(KeepOutcome::Failed(refused)), now);
        let told = overlay.model(now, 0, METRIC).keep_told.expect("how it ended");
        assert_eq!(told, TextLine::new(words::KEEP_CANCELED, Tone::Hint));
    }

    #[test]
    fn territory_keep_forgets_how_it_ends_when_overlay_turned_off() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        overlay.prefs(TerritoryPrefs::default(), now);
        assert_eq!(overlay.model(now, 0, METRIC).keep_progress, None);
        overlay.keep_reported(kept(KeepOutcome::Canceled), now);
        assert_eq!(overlay.model(now, 0, METRIC).keep_told, None);

        // Waiting, it ends at once and says nothing.
        let mut overlay = asking(now);
        let _view = overlay.due(now + SETTLE).expect("a plan");
        assert!(overlay.keep(KeepRadius::Small, Some(HERE), Distance::Meters, now).is_none());
        overlay.prefs(TerritoryPrefs::default(), now);
        let model = overlay.model(now, 0, METRIC);
        assert_eq!((model.keep_progress, model.keep_told), (None, None));
    }

    #[test]
    fn territory_keep_words_failure_without_error_text_when_a_fetch_fails() {
        let now = Instant::now();
        let mut overlay = keeping(now);
        let url = format!("http://127.0.0.1:9/{POISON}");
        let failed = FetchError::Site(SiteError::Unreached { url, error: POISON.to_owned() });
        overlay.keep_reported(kept(KeepOutcome::Failed(failed)), now);

        let told = overlay.model(now, 0, METRIC).keep_told.expect("how it ended");
        assert_eq!(
            told,
            TextLine::new(
                "WDGWars could not be reached: check the phone's connection",
                Tone::Fault
            )
        );
        for word in POISON.split(' ') {
            assert!(!told.text.contains(word), "{word} in {}", told.text);
        }

        let mut overlay = keeping(now);
        overlay.keep_reported(kept(KeepOutcome::Stopped), now);
        let told = overlay.model(now, 0, METRIC).keep_told.expect("how it ended");
        assert_eq!(told, TextLine::new(words::TERRITORY_STOPPED, Tone::Fault));
    }

    #[test]
    fn territory_keep_passes_whole_circle_to_trim_when_fetching_each_region() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("data").join("territories.db");
        let (lat, lon) = HERE;
        let meters = 400_000.0;
        let ask = KeepAsk { lat, lon, meters, cancel: Arc::new(AtomicBool::new(false)) };
        let plan = KeepPlan::new(lat, lon, meters).expect("a plan");
        let mut asked = Vec::new();
        let planned = std::cell::Cell::new(None);
        let commits = std::cell::Cell::new(0);

        let report = keep_with(
            &path,
            &ask,
            || 1_800_000_000,
            |of| planned.set(Some(of)),
            || commits.set(commits.get() + 1),
            |region, keep, _into, now| {
                asked.push((region, keep.to_vec(), now));
                Ok(fetched(region))
            },
        );

        let requests = plan.requests(&[], 1_800_000_000);
        assert!(requests.len() > 1, "a circle wider than one region");
        assert_eq!(planned.get(), Some(u32::try_from(requests.len()).unwrap()));
        assert_eq!(commits.get(), requests.len());
        let regions: Vec<Region> = asked.iter().map(|(region, _, _)| *region).collect();
        assert_eq!(regions, requests);
        // Each fetch keeps the whole circle, so a later one never evicts an earlier one.
        for (_, keep, now) in &asked {
            assert_eq!(keep, plan.keep());
            assert_eq!(*now, 1_800_000_000);
        }
        assert!(matches!(report.outcome, KeepOutcome::Kept { cells: 0 }));
        assert_eq!(report.stored, Some(Stored::default()), "the file is empty");
    }

    #[test]
    fn territory_keep_stops_at_first_failure_when_a_fetch_fails() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("territories.db");
        let (lat, lon) = HERE;
        let ask = KeepAsk { lat, lon, meters: 400_000.0, cancel: Arc::new(AtomicBool::new(false)) };
        let fetches = std::cell::Cell::new(0);
        let commits = std::cell::Cell::new(0);

        let report = keep_with(
            &path,
            &ask,
            || 0,
            |_| {},
            || commits.set(commits.get() + 1),
            |region, _keep, _into, _now| {
                fetches.set(fetches.get() + 1);
                if fetches.get() == 2 {
                    Err(FetchError::RegionTooLarge)
                } else {
                    Ok(fetched(region))
                }
            },
        );

        assert_eq!((fetches.get(), commits.get()), (2, 1));
        assert!(matches!(report.outcome, KeepOutcome::Failed(FetchError::RegionTooLarge)));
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
