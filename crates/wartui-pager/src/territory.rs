//! WDGWars territories on the Pager's map: when to read the cache and when to ask the site, what a
//! read comes to, projected for the camera, and what the map's bottom line says about it.
//!
//! [`Overlay`] is pure: it takes the clock as an argument, so a test decides it. The loop holds it,
//! runs the [`ReadAsk`] and [`FetchAsk`] it returns on blocking threads ([`read`], [`fetch`]), and
//! hands back what they report. A read takes 30 to 60 ms on the Pager, so it never runs on the
//! loop's thread.
//!
//! **It reads and asks only while a Map is up, a WDGWars key is set and `[pager] territories` is
//! not `false`** ([`Overlay::open`]). With neither, nothing is read or fetched, and the map draws
//! as it would with no territories at all.
//!
//! **A read covers the screen padded by half a screen each side, at one zoom.** It is kept while
//! the screen stays inside it at that zoom, so a pan of a third of the screen, or the position
//! moving under a following camera, reads nothing. A camera that leaves it, a zoom, or a commit
//! reads again. Its cells are projected once, into [`World`] pixels, so a frame only shifts and
//! scales integers: the Pager has no floating-point unit, and a row's edge takes Mercator's trig.
//! A cell's west and east edges are exact integer arithmetic, so neighbors share their edge.
//!
//! **One fetch at a time, for the last read's box.** A new box plans at once, after any hold, as
//! does a commit, so a box larger than one region takes several fetches in turn
//! (`wartui_app::territory::next_request`). A view with nothing due plans again in
//! `REPLAN_EVERY`, as its tiles age past `REFRESH_AGE`, the phone's default, which the Pager has no
//! row to change. A failure holds automatic requests for `FAILED_HOLD`, so a site that is down, or
//! a Pager with no network, is not asked again on every pan, and the cache's cells stay drawn,
//! whatever their age. A closed Map cancels its fetch, whose ending is then ignored; the next Map
//! waits for it to report before it asks.
//!
//! **A keep for offline holds the one request** (`crate::keep`). While a keep's territories wait or
//! run, the overlay starts no fetch of its own ([`Overlay::pause`]): the keep waits for a fetch
//! already running to report, and the overlay plans again once the keep's part ends, with the file's
//! revision moved, since the keep's commits may have stored the view's tiles.
//!
//! **A failure is logged once**: a fetch that fails again in the same words, after each hold, is
//! not logged again ([`Overlay::fetched`]). Its line says what failed, never the error's words.
//!
//! **No box reaches a log.** A request's query and a read's box say where the operator is. A
//! [`ReadAsk`], a [`FetchAsk`] and the [`Overlay`] have no `Debug`; the jobs log counts and
//! durations alone; `wartui_app::territory` cuts the query from an error; and the Pager's log file
//! caps `ureq`, which writes the query in its own lines, at `info` (`wartui_desktop::log`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use wartui_app::settings::ApiKeys;
use wartui_app::territory::{
    Client, FAILED_HOLD, FetchError, REFRESH_AGE, REPLAN_EVERY, Step, fetch_next,
};
use wartui_app::upload::SiteError;
use wartui_core::territory::{Bounds, CellsIn, Reader, View, ViewIn};
use wartui_core::trail::TrailPoint;

use crate::map::{Camera, Extent, WORLD_WIDTH, World, grids, outlines, territory_cap};

/// The file's name, in the state directory.
pub const FILE: &str = "territories.db";

/// A micro-degree span of 1°: a tile's side.
const TILE: i64 = 1_000_000;

/// What the territories need the map's bottom line to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// The site refused the WDGWars key.
    KeyRefused,
    /// The view holds more cells than the Pager paints in a frame.
    TooMany,
    /// A fetch is under way.
    Fetching,
    /// The last fetch did not reach the site: the cache is shown.
    Unreached,
    /// The last fetch failed otherwise: the cache is shown.
    Failed,
    /// The screen's fetched tiles hold no cell.
    NoneHere,
}

/// Why a fetch stored nothing, as the line words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The request never reached the site: no network, or the site is down.
    Unreached,
    /// The site refused the key.
    KeyRefused,
    /// Anything else.
    Failed,
}

impl Failure {
    /// What `error` counts as, or `None` for a canceled fetch, which is no failure.
    #[must_use]
    pub const fn of(error: &FetchError) -> Option<Self> {
        match error {
            FetchError::Canceled => None,
            FetchError::Site(SiteError::Unreached { .. } | SiteError::Unsent { .. }) => {
                Some(Self::Unreached)
            }
            FetchError::Site(
                SiteError::CredentialsRejected { .. } | SiteError::LoginRequired { .. },
            ) => Some(Self::KeyRefused),
            FetchError::Site(_)
            | FetchError::Answer(_)
            | FetchError::Store(_)
            | FetchError::RegionTooLarge => Some(Self::Failed),
        }
    }

    /// The line that says it.
    #[must_use]
    pub const fn said(self) -> Said {
        match self {
            Self::Unreached => Said::Unreached,
            Self::KeyRefused => Said::KeyRefused,
            Self::Failed => Said::Failed,
        }
    }
}

/// A read to run: the cells in a box at a zoom, for a revision of the file. No `Debug`: it holds
/// the box.
pub struct ReadAsk {
    bounds: Bounds,
    zoom: u8,
    span: Extent,
    revision: u64,
}

/// A fetch to run for a box. No `Debug`: it holds the box.
pub struct FetchAsk {
    view: Bounds,
    zoom: u8,
    cancel: Arc<AtomicBool>,
}

/// How a fetch ended.
pub enum Fetch {
    /// Nothing in the box was due.
    NothingDue,
    /// A region was fetched and committed.
    Fetched,
    /// It stored nothing.
    Failed(FetchError),
    /// Its thread ended before it reported.
    Stopped,
}

/// What a job tells the loop.
pub enum News {
    /// A fetch planned a region and is asking for it.
    Fetching,
    /// A fetch ended.
    Fetched(Fetch),
    /// A read ended.
    Read(Layer),
    /// A read's thread ended before it reported.
    Unread,
}

/// A read of the cache, projected: what the map draws at its zoom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// The zoom it was read for.
    pub zoom: u8,
    /// The box it covers.
    pub span: Extent,
    /// The file's revision, as the overlay counted it, when it was asked for.
    revision: u64,
    /// What it holds.
    pub cells: Cells,
}

/// What a read holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cells {
    /// The held cells, or runs of them, and the fetched tiles that meet the box.
    Shown {
        /// Each a fill in its gang's color.
        patches: Vec<Patch>,
        /// The fetched tiles, with their grid lines at a zoom that draws them.
        tiles: Vec<TileGrid>,
    },
    /// More cells than [`territory_cap`]: nothing is drawn.
    OverCap,
}

impl Cells {
    /// Nothing held and nothing fetched.
    const EMPTY: Self = Self::Shown { patches: Vec::new(), tiles: Vec::new() };
}

/// A held cell, or a run of one gang's cells in a row, in [`World`] pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patch {
    /// Its north-west corner.
    pub min: World,
    /// Its south-east corner.
    pub max: World,
    /// Its gang's color, `0xRRGGBB`.
    pub rgb: u32,
}

/// A fetched tile, in [`World`] pixels, and where its grid's lines fall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileGrid {
    /// Its north-west corner.
    pub min: World,
    /// Its south-east corner.
    pub max: World,
    /// Each column edge's `x`, west to east: none at a zoom that draws no grid.
    pub xs: Vec<i64>,
    /// Each row edge's `y`, north to south: none at a zoom that draws no grid.
    pub ys: Vec<i64>,
}

/// The fetch running.
struct Running {
    cancel: Arc<AtomicBool>,
    /// It has planned a region and is asking for it.
    fetching: bool,
}

/// The territories' state on the map (the module's `//!`). It holds no key.
#[derive(Default)]
pub struct Overlay {
    /// A key is set and the setting on.
    asks: bool,
    /// A Map is up.
    up: bool,
    /// Moves with each commit.
    revision: u64,
    /// The box the last read was asked for, which fetches plan for, and its zoom.
    view: Option<(Bounds, u8, Extent)>,
    /// A read runs.
    reading: bool,
    /// The last read.
    layer: Option<Layer>,
    /// The fetch running.
    job: Option<Running>,
    /// When to plan next.
    plan_at: Option<Instant>,
    /// Automatic requests wait until then.
    held_until: Option<Instant>,
    /// How the last fetch failed, until one succeeds or finds nothing due.
    failure: Option<Failure>,
    /// The last failure logged, in its own words, so one that repeats is logged once.
    logged: Option<String>,
    /// A keep for offline holds the one request.
    paused: bool,
}

impl Overlay {
    /// No Map up.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A Map came up; it reads and asks when `asks`: a WDGWars key is set and the setting on. A
    /// failure from an earlier Map is forgotten, and its hold kept.
    pub fn open(&mut self, asks: bool) {
        self.up = true;
        self.asks = asks;
        self.failure = None;
    }

    /// The Map went away: a running fetch is canceled, and what was read dropped.
    pub fn close(&mut self) {
        self.up = false;
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.view = None;
        self.layer = None;
        self.plan_at = None;
    }

    /// Whether a Map is up.
    #[must_use]
    pub const fn is_up(&self) -> bool {
        self.up
    }

    /// The camera is at `camera` as of `now`. Returns the read to run when the last read does not
    /// cover it, at its zoom and the file's revision, and none runs. A new box also plans a fetch
    /// for it, after any hold.
    pub fn camera(&mut self, camera: &Camera, now: Instant) -> Option<ReadAsk> {
        if !self.asks || !self.up || self.reading {
            return None;
        }
        let screen = camera.span(0);
        if self.layer.as_ref().is_some_and(|layer| {
            layer.zoom == camera.zoom && layer.revision == self.revision && layer.span.holds(screen)
        }) {
            return None;
        }
        let span = camera.span(1);
        let bounds = bounds_of(span)?;
        let moved =
            self.view.as_ref().is_none_or(|&(_, zoom, seen)| zoom != camera.zoom || seen != span);
        if moved {
            self.view = Some((bounds, camera.zoom, span));
            self.plan_at = Some(self.after_hold(now));
        }
        self.reading = true;
        Some(ReadAsk { bounds, zoom: camera.zoom, span, revision: self.revision })
    }

    /// A read came to `layer`. Kept while a Map that asks is up: a stale one stays drawn until the
    /// next read replaces it.
    pub fn read(&mut self, layer: Layer) {
        self.reading = false;
        if self.up && self.asks {
            self.layer = Some(layer);
        }
    }

    /// A read's thread ended before it reported: the next camera reads again.
    pub fn unread(&mut self) {
        self.reading = false;
    }

    /// A keep for offline takes the one request: no fetch of the overlay's starts until
    /// [`Self::resume`]. One running goes on; [`Self::busy`] says when it has reported.
    pub const fn pause(&mut self) {
        self.paused = true;
    }

    /// The keep's territories ended as of `now`: the overlay asks again, and reads the file again,
    /// since the keep's commits may have stored the view's tiles.
    pub fn resume(&mut self, now: Instant) {
        if !self.paused {
            return;
        }
        self.paused = false;
        self.revision += 1;
        if self.view.is_some() {
            self.plan_at = Some(self.after_hold(now));
        }
    }

    /// Whether a fetch of the overlay's runs, a canceled one included until it reports.
    #[must_use]
    pub const fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The fetch to start as of `now`: one is planned and due, none runs, and no keep holds the
    /// request.
    pub fn due(&mut self, now: Instant) -> Option<FetchAsk> {
        if self.paused || !self.asks || !self.up || self.job.is_some() || self.plan_at? > now {
            return None;
        }
        let (view, zoom, _) = *self.view.as_ref()?;
        self.plan_at = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(Running { cancel: Arc::clone(&cancel), fetching: false });
        Some(FetchAsk { view, zoom, cancel })
    }

    /// The running fetch planned a region and is asking for it.
    pub fn fetching(&mut self) {
        if let Some(job) = &mut self.job {
            job.fetching = true;
        }
    }

    /// The running fetch ended as `fetch`, as of `now`. Returns the failure to log: one not
    /// logged since the last success, in other words than the last.
    pub fn fetched(&mut self, fetch: Fetch, now: Instant) -> Option<FetchError> {
        let canceled = self.job.take().is_none_or(|job| job.cancel.load(Ordering::Relaxed));
        if canceled || !self.up {
            return None;
        }
        let next = match fetch {
            Fetch::Fetched => {
                self.revision += 1;
                self.failure = None;
                self.logged = None;
                self.held_until = None;
                now
            }
            Fetch::NothingDue => {
                self.failure = None;
                now + REPLAN_EVERY
            }
            Fetch::Failed(error) => {
                let failure = Failure::of(&error)?;
                self.failure = Some(failure);
                let end = now + FAILED_HOLD;
                self.held_until = Some(end);
                self.plan_at = Some(self.plan_at.map_or(end, |at| at.max(end)));
                let words = error.to_string();
                if self.logged.as_ref() == Some(&words) {
                    return None;
                }
                self.logged = Some(words);
                return Some(error);
            }
            Fetch::Stopped => {
                self.failure = Some(Failure::Failed);
                let end = now + FAILED_HOLD;
                self.held_until = Some(end);
                end
            }
        };
        // A box that moved during the fetch planned already; plan for it no sooner than a hold.
        self.plan_at = Some(self.plan_at.map_or(next, |at| at.min(next)).max(self.after_hold(now)));
        None
    }

    /// When [`Self::due`] next starts a fetch: `None` while one runs, a keep holds the request, or
    /// none is planned.
    #[must_use]
    pub fn wake_at(&self) -> Option<Instant> {
        let ready =
            !self.paused && self.asks && self.up && self.job.is_none() && self.view.is_some();
        if ready { self.plan_at } else { None }
    }

    /// The last read, when it was read at `zoom`: a read at another zoom draws nothing.
    #[must_use]
    pub fn layer_at(&self, zoom: u8) -> Option<&Layer> {
        self.layer.as_ref().filter(|layer| layer.zoom == zoom)
    }

    /// What the map's bottom line says for `camera`, if anything, most pressing first.
    #[must_use]
    pub fn said(&self, camera: &Camera) -> Option<Said> {
        if !self.asks || !self.up {
            return None;
        }
        if self.failure == Some(Failure::KeyRefused) {
            return Some(Said::KeyRefused);
        }
        let layer = self.layer_at(camera.zoom);
        if layer.is_some_and(|layer| layer.cells == Cells::OverCap) {
            return Some(Said::TooMany);
        }
        if self.job.as_ref().is_some_and(|job| job.fetching) {
            return Some(Said::Fetching);
        }
        if let Some(failure) = self.failure {
            return Some(failure.said());
        }
        let Cells::Shown { patches, tiles } = &layer?.cells else { return None };
        let screen = camera.span(0);
        let meets = |min: World, max: World| {
            min.x < screen.max.x
                && screen.min.x < max.x
                && min.y < screen.max.y
                && screen.min.y < max.y
        };
        let fetched = tiles.iter().any(|tile| meets(tile.min, tile.max));
        let held = patches.iter().any(|patch| meets(patch.min, patch.max));
        (fetched && !held).then_some(Said::NoneHere)
    }

    /// The soonest an automatic request may go: `now`, or a hold's end.
    fn after_hold(&self, now: Instant) -> Instant {
        self.held_until.map_or(now, |end| end.max(now))
    }
}

/// The WDGWars key a Map's territories are fetched with: `None` while `on`, `[pager]
/// territories`, is off, or `keys` holds no WDGWars key, and the map then shows none.
#[must_use]
pub fn key(keys: &ApiKeys, on: bool) -> Option<String> {
    let key = keys.wdgwars.trim();
    (on && !key.is_empty()).then(|| key.to_owned())
}

/// `span` in degrees, as a box a read and a fetch take.
fn bounds_of(span: Extent) -> Option<Bounds> {
    let north_west = span.min.point();
    let south_east = span.max.point();
    Bounds::from_degrees(south_east.lat, north_west.lon, north_west.lat, south_east.lon)
}

/// Read the cells `ask` covers from the territories at `path`, and project them. Blocking. A
/// missing file, or one no fetch has filled, holds nothing; a read that fails is logged, without
/// the box, and holds nothing.
#[must_use]
pub fn read(path: &Path, ask: &ReadAsk) -> Layer {
    let began = Instant::now();
    let cap = territory_cap(ask.zoom);
    let merge = !outlines(ask.zoom);
    let cells = if path.exists() {
        match Reader::open(path).and_then(|reader| reader.view_in(ask.bounds, cap, merge)) {
            Ok(view) => project(view, ask),
            Err(error) => {
                tracing::warn!(%error, "reading the WDGWars territory cells in view");
                Cells::EMPTY
            }
        }
    } else {
        Cells::EMPTY
    };
    let (patches, tiles) = match &cells {
        Cells::Shown { patches, tiles } => (patches.len(), tiles.len()),
        Cells::OverCap => (0, 0),
    };
    tracing::debug!(
        read_ms = began.elapsed().as_millis(),
        zoom = ask.zoom,
        cap,
        merge,
        over_cap = cells == Cells::OverCap,
        patches,
        tiles,
        "read WDGWars territory cells in view"
    );
    Layer { zoom: ask.zoom, span: ask.span, revision: ask.revision, cells }
}

/// `read`'s cells and tiles in [`World`] pixels, each near the box's middle across the
/// antimeridian.
fn project(read: ViewIn, ask: &ReadAsk) -> Cells {
    let view = match read.cells {
        CellsIn::NoData => return Cells::EMPTY,
        CellsIn::OverCap => return Cells::OverCap,
        CellsIn::View(view) => view,
    };
    let middle = ask.span.min.x + (ask.span.max.x - ask.span.min.x) / 2;
    let mut rows = Rows::default();
    let View { lat_step, lng_step, runs } = view;
    let (lat_step, lng_step) = (i64::from(lat_step), i64::from(lng_step));
    let patches = runs
        .iter()
        .map(|run| {
            let lng = i64::from(run.lng);
            let (west, east) = edges(lng, lng + i64::from(run.cells) * lng_step, middle);
            let lat = i64::from(run.lat);
            let (north, south) = (rows.y(lat + lat_step), rows.y(lat));
            let (min, max) = (World { x: west, y: north }, World { x: east, y: south });
            Patch { min, max, rgb: run.color.rgb() }
        })
        .collect();
    let grid = grids(ask.zoom);
    let tiles = read
        .tiles
        .iter()
        .map(|tile| {
            let (lat, lng) = (i64::from(tile.lat) * TILE, i64::from(tile.lng) * TILE);
            let (west, east) = edges(lng, lng + TILE, middle);
            let (north, south) = (rows.y(lat + TILE), rows.y(lat));
            let lines = |step: i64| (0..=TILE / step).map(move |k| k * step);
            let (xs, ys) = if grid {
                let xs = lines(lng_step).map(|d| edges(lng, lng + d, middle).1).collect();
                let ys = lines(lat_step).map(|d| rows.y(lat + TILE - d)).collect();
                (xs, ys)
            } else {
                (Vec::new(), Vec::new())
            };
            TileGrid { min: World { x: west, y: north }, max: World { x: east, y: south }, xs, ys }
        })
        .collect();
    Cells::Shown { patches, tiles }
}

/// Each latitude's [`World`] `y`, worked out once a read: it takes Mercator's trig.
#[derive(Default)]
struct Rows(HashMap<i64, i64>);

impl Rows {
    /// The `y` of latitude `micro`, in micro-degrees.
    fn y(&mut self, micro: i64) -> i64 {
        *self
            .0
            .entry(micro)
            .or_insert_with(|| World::of(TrailPoint { lat: micro as f64 / 1e6, lon: 0.0 }).y)
    }
}

/// The [`World`] `x` of longitude `micro`, in micro-degrees, to the nearest pixel: integer
/// arithmetic, so a cell's east edge is its neighbor's west edge exactly.
const fn x_of(micro: i64) -> i64 {
    ((micro + 180 * TILE) * WORLD_WIDTH + 180 * TILE).div_euclid(360 * TILE)
}

/// The west and east edges, in [`World`] pixels, of the longitudes from `west` to `east` in
/// micro-degrees, moved a whole turn east or west so the west lies nearest `middle`.
const fn edges(west: i64, east: i64, middle: i64) -> (i64, i64) {
    let (x0, x1) = (x_of(west), x_of(east));
    let turns = (middle - x0 + WORLD_WIDTH / 2).div_euclid(WORLD_WIDTH);
    (x0 + turns * WORLD_WIDTH, x1 + turns * WORLD_WIDTH)
}

/// Fetch the next region due for `ask`'s box into the territories at `path` through `client`,
/// stamping it `now` (Unix seconds). Blocking. `fetching` runs once a region is planned, before it
/// is asked for. Logs counts and durations alone; the caller logs a failure.
pub fn fetch(
    path: &Path,
    client: &Client,
    ask: &FetchAsk,
    now: i64,
    fetching: impl FnOnce(),
) -> Fetch {
    let planned = |region: wartui_core::territory::Region| {
        fetching();
        tracing::debug!(tiles = region.tiles(), "fetching WDGWars territories");
    };
    let zoom = f64::from(ask.zoom);
    match fetch_next(path, client, ask.view, zoom, REFRESH_AGE, now, &ask.cancel, planned) {
        Ok(Step::NothingDue { .. }) => Fetch::NothingDue,
        Ok(Step::Fetched(fetched)) => {
            tracing::debug!(
                tiles = fetched.tiles,
                cells = fetched.cells,
                decoded = fetched.decoded,
                waited_ms = fetched.waited.as_millis(),
                imported_ms = fetched.imported.as_millis(),
                trimmed_ms = fetched.trimmed.as_millis(),
                "fetched WDGWars territories"
            );
            Fetch::Fetched
        }
        Err(error) => Fetch::Failed(error),
    }
}
