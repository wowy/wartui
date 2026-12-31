//! Keeping the map's street tiles for offline use: the press, the wait for a position, the plan
//! and every line the operator reads. The phone runs the download.
//!
//! **OpenFreeMap's terms set the limits**, quoted in `wartui_app::openfreemap`, which holds them
//! for the Pager too:
//!
//! - One press is one download. Nothing here starts one by itself or retries one.
//! - A plan holds at most [`STREETS_TILE_CAP`] tiles. The order carries [`STREETS_BYTE_CAP`], which
//!   the phone stops at, and [`STREETS_PARALLEL`], which it holds its requests to. The phone sends
//!   the app's own User-Agent.
//!
//! **The top zoom falls with the radius.** OpenFreeMap's TileJSON gives `maxzoom` 14
//! ([`STREETS_TOP_ZOOM`]), and 3,000 tiles at zoom 14 cover only about 20 to 25 mi around the
//! phone. So a plan takes every zoom from 0 up to the highest whose running total stays within the
//! cap, and a wider radius keeps less detail. The tiles are 512-pixel vector tiles, so the map at
//! zoom z draws tile zoom z, and the count is the slippy-map count at each zoom
//! (`wartui_app::openfreemap::top_zoom`).
//!
//! **The plan is the circle's bounding box**, since MapLibre's offline region is a box and a zoom
//! range (`wartui_app::openfreemap::TileBox`). The box is clamped to Web Mercator's latitudes. It
//! never wraps the antimeridian: a MapLibre box cannot cross it, so a box that reaches it keeps only
//! the phone's side.
//!
//! **The core plans and the phone fetches.** Only MapLibre's `OfflineManager` fills the map's tile
//! database, so the model carries a [`StreetsOrder`] while a keep runs, and the phone reports its
//! progress and its end, by the order's id. A report with any other id is ignored, so a download
//! canceled or replaced changes nothing when it reports late. CANCEL is the core's own: the order
//! leaves the model, and the phone stops the download when it does.
//!
//! **A keep stopped at the byte cap holds part of its area.** MapLibre fetches each zoom in turn,
//! row by row, so it holds the lower zooms and part of the top one. Its line counts the tiles the
//! phone last reported and says part of the area may show less detail: the core does not know
//! which part.
//!
//! **It is apart from the territories' keep** ([`territory`](super::territory)): another site,
//! other terms, and no WDGWars key or overlay to wait for. Only the wait for a position is shared
//! ([`locate`](super::locate)), with its reasons. Turning the streets off ends a keep and forgets
//! how the last one ended.
//!
//! **The phone keeps up to five areas**, a MapLibre region each, by the rule the Pager keeps
//! (`wartui_app::openfreemap::place`): a keep near an area's center replaces it, any other adds
//! one, and with five kept it replaces the oldest. The core places a keep as it starts, against the
//! areas the phone last reported, and the order names the region it replaces in `replaces`. The
//! phone drops that region only once the keep ends kept or capped, so a keep that fails leaves
//! every area. The phone removes a region itself, on the operator's confirm, and reports the rest.
//!
//! **No coordinate reaches a log.** A plan's center and box say where the operator is, so
//! [`StreetsPlan`]'s, [`StreetsOrder`]'s and [`StreetsHeld`]'s `Debug` print ids, zooms and counts
//! alone, and the keep's state has no `Debug`. An area's row says how far it lies from the phone,
//! in whole miles or kilometers, on screen only.

use std::fmt;

use tokio::time::Instant;
use wartui_app::openfreemap::{KeptCenter, Placement, TileBox, place, top_zoom};
use wartui_core::feed::FeedLoss;

use super::locate::Locating;
use super::territory::{KeepProgress, KeepRadius};
use crate::host::Host;
use crate::model::{TextLine, Tone};
use crate::settings::{Distance, Units};
use crate::wording::map as words;

/// The most tiles one download takes, by OpenFreeMap's terms.
pub use wartui_app::openfreemap::TILE_CAP as STREETS_TILE_CAP;

/// The most bytes one download takes, by OpenFreeMap's terms: 50 MB, in decimal megabytes.
pub use wartui_app::openfreemap::BYTE_CAP as STREETS_BYTE_CAP;

/// The most requests one download makes at once, by OpenFreeMap's terms.
pub use wartui_app::openfreemap::PARALLEL as STREETS_PARALLEL;

/// The highest zoom OpenFreeMap serves: its TileJSON's `maxzoom`.
pub use wartui_app::openfreemap::TOP_ZOOM as STREETS_TOP_ZOOM;

/// The most areas the phone keeps.
pub use wartui_app::openfreemap::KEPT_AREAS as STREETS_AREAS;

/// The tiles one press keeps: a box in degrees and a zoom range. Its `Debug` prints the zooms and
/// the tile count alone.
#[derive(Clone, Copy, PartialEq)]
pub struct StreetsPlan {
    /// The south edge.
    pub south: f64,
    /// The west edge, never east of `east`.
    pub west: f64,
    /// The north edge.
    pub north: f64,
    /// The east edge.
    pub east: f64,
    /// The lowest zoom kept: 0.
    pub min_zoom: u8,
    /// The highest zoom kept.
    pub top_zoom: u8,
    /// The tiles of every zoom kept, together.
    pub tiles: u32,
}

impl fmt::Debug for StreetsPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreetsPlan")
            .field("min_zoom", &self.min_zoom)
            .field("top_zoom", &self.top_zoom)
            .field("tiles", &self.tiles)
            .finish_non_exhaustive()
    }
}

impl StreetsPlan {
    /// The plan for the circle of `meters` around `lat`, `lon` in degrees. `None` for a center
    /// that is not finite or lies off the globe, or a radius that is not finite and positive.
    #[must_use]
    pub fn new(lat: f64, lon: f64, meters: f64) -> Option<Self> {
        let area = TileBox::around(lat, lon, meters)?;
        let (top_zoom, tiles) =
            top_zoom(&area, 0..=STREETS_TOP_ZOOM, STREETS_TILE_CAP).unwrap_or((0, 0));
        let TileBox { south, west, north, east } = area;
        Some(Self { south, west, north, east, min_zoom: 0, top_zoom, tiles })
    }
}

/// One area the phone reports it holds of the streets kept. Its `Debug` prints the id and the
/// counts alone.
#[derive(Clone, Copy, PartialEq)]
pub struct StreetsHeld {
    /// The phone's region id: [`StreetsOrder::replaces`] and a removal name it.
    pub id: u64,
    /// The tiles held.
    pub tiles: u32,
    /// The tiles planned. Fewer held means the keep is incomplete.
    pub of: u32,
    /// The highest zoom planned.
    pub top_zoom: u8,
    /// The bytes held.
    pub bytes: u64,
    /// The keep's center, in degrees.
    pub lat: f64,
    /// The keep's center, in degrees.
    pub lon: f64,
    /// The keep's radius, in meters.
    pub meters: f64,
    /// When the keep started, in Unix seconds.
    pub kept_unix: i64,
}

impl fmt::Debug for StreetsHeld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreetsHeld")
            .field("id", &self.id)
            .field("tiles", &self.tiles)
            .field("of", &self.of)
            .field("top_zoom", &self.top_zoom)
            .field("bytes", &self.bytes)
            .field("kept_unix", &self.kept_unix)
            .finish_non_exhaustive()
    }
}

impl StreetsHeld {
    /// The area's center as the placement rule takes it.
    const fn center(&self) -> KeptCenter {
        KeptCenter {
            id: self.id,
            lat: self.lat,
            lon: self.lon,
            meters: self.meters,
            kept_unix: self.kept_unix,
        }
    }
}

/// How the phone's download ended. A cancel is the core's own, so the phone never reports one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreetsEnd {
    /// Every tile planned is kept.
    Kept,
    /// It stopped at [`STREETS_BYTE_CAP`].
    Capped,
    /// It failed.
    Failed(StreetsFault),
}

/// Why the phone's download failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreetsFault {
    /// The tiles could not be fetched.
    Network,
    /// The tiles could not be saved on the phone.
    Storage,
}

/// The download the phone runs while a keep runs. Its `Debug` prints the ids, the zooms and the
/// tile count alone.
#[derive(Clone, PartialEq)]
pub struct StreetsOrder {
    /// Names this keep: its progress and its end carry it.
    pub id: u64,
    /// The keep's center, in degrees, for the region's record.
    pub lat: f64,
    /// The keep's center, in degrees, for the region's record.
    pub lon: f64,
    /// The keep's radius, in meters, for the region's record.
    pub meters: f64,
    /// When the keep started, in Unix seconds, for the region's record.
    pub kept_unix: i64,
    /// The region this keep replaces once it ends kept or capped, by its id; `None` adds one.
    pub replaces: Option<u64>,
    /// The box's south edge, in degrees.
    pub south: f64,
    /// The box's west edge, in degrees, never east of `east`.
    pub west: f64,
    /// The box's north edge, in degrees.
    pub north: f64,
    /// The box's east edge, in degrees.
    pub east: f64,
    /// The lowest zoom to keep.
    pub min_zoom: u8,
    /// The highest zoom to keep.
    pub top_zoom: u8,
    /// The tiles planned.
    pub tiles: u32,
    /// Stop once this many bytes are kept: [`STREETS_BYTE_CAP`].
    pub max_bytes: u64,
    /// Make at most this many requests at once: [`STREETS_PARALLEL`].
    pub parallel: u32,
}

impl fmt::Debug for StreetsOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreetsOrder")
            .field("id", &self.id)
            .field("replaces", &self.replaces)
            .field("kept_unix", &self.kept_unix)
            .field("min_zoom", &self.min_zoom)
            .field("top_zoom", &self.top_zoom)
            .field("tiles", &self.tiles)
            .finish_non_exhaustive()
    }
}

/// One radius to keep the streets within, worded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreetsChoice {
    /// The radius to send back.
    pub radius: KeepRadius,
    /// It, worded in the units set: `50 mi`, `80 km`.
    pub label: String,
    /// What a keep there takes, around the phone now: `to zoom 13, 2,475 tiles, up to 50 MB`.
    pub estimate: String,
}

/// Keeping the streets for offline use, as the Map tab shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct StreetsKeepModel {
    /// The three radii, worded in the units set.
    pub radii: Vec<StreetsChoice>,
    /// While a keep waits or runs: the tiles kept of those planned, worded. Offer CANCEL then.
    pub progress: Option<KeepProgress>,
    /// How the last keep ended, until the next starts or the streets are turned off.
    pub told: Option<TextLine>,
    /// The areas the phone reports it holds, together: `3 of 5 offline areas saved, 112.4 MB`.
    /// `None` for none.
    pub total: Option<TextLine>,
    /// Each area the phone holds, newest first.
    pub areas: Vec<StreetsArea>,
    /// What a keep around the phone does to the areas: `saving here adds an area`. `None` with no
    /// position, or with the streets off.
    pub next: Option<TextLine>,
    /// The download to run, while a keep runs.
    pub order: Option<StreetsOrder>,
}

/// One area the phone holds, worded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreetsArea {
    /// The phone's region id, which a removal names.
    pub id: u64,
    /// `saved 3 days ago, 50 mi, 2,475 tiles to zoom 13, 31.2 MB, here`.
    pub line: TextLine,
}

/// The keep, as the app core holds it. No `Debug`: a running keep holds its box.
pub(crate) struct StreetsKeep {
    /// The phone or tablet the app runs on, which its lines name.
    host: Host,
    keep: Keep,
    /// How the last keep ended.
    told: Option<TextLine>,
    /// What the phone reports it holds.
    held: Vec<StreetsHeld>,
    /// The streets are drawn on the map.
    streets_on: bool,
    /// The last order's id.
    ids: u64,
}

/// Where the keep stands.
enum Keep {
    /// None asked for.
    Idle,
    /// Asked for with no position: it waits for one.
    Locating(Locating),
    /// Its order is in the model.
    Running(Running),
}

/// A keep the phone runs.
struct Running {
    id: u64,
    plan: StreetsPlan,
    /// Its center, its radius in meters, when it started, and the area it replaces.
    record: Record,
    /// The radius worded, for how it ends.
    label: String,
    /// The tiles and bytes kept, as last reported.
    reported: Option<(u32, u64)>,
}

/// What a running keep's order carries for the region's record.
#[derive(Clone, Copy)]
struct Record {
    lat: f64,
    lon: f64,
    meters: f64,
    kept_unix: i64,
    replaces: Option<u64>,
}

impl StreetsKeep {
    /// No keep on `host`, the streets on.
    pub(crate) const fn new(host: Host) -> Self {
        Self { host, keep: Keep::Idle, told: None, held: Vec::new(), streets_on: true, ids: 0 }
    }

    /// The phone's switch for the streets on the map. Off ends a keep and forgets how the last one
    /// ended.
    pub(crate) fn switch(&mut self, on: bool) {
        self.streets_on = on;
        if !on {
            self.keep = Keep::Idle;
            self.told = None;
        }
    }

    /// The operator's press at `radius` in `distance`'s units, around `here`, at `unix_now` in
    /// Unix seconds. Refused while the streets are off or a keep waits or runs. With no position it
    /// waits for one ([`Self::located`]).
    pub(crate) fn keep(
        &mut self,
        radius: KeepRadius,
        here: Option<(f64, f64)>,
        distance: Distance,
        (now, unix_now): (Instant, i64),
    ) {
        if !self.streets_on || !matches!(self.keep, Keep::Idle) {
            return;
        }
        self.told = None;
        let locating = Locating::new(radius, distance, now);
        let meters = locating.meters();
        self.keep = match placed(here, meters).zip(here) {
            Some((plan, at)) => self.start(plan, locating.label(), (at, meters, unix_now)),
            None => Keep::Locating(locating),
        };
    }

    /// While a keep waits for a position: `here`, the position now, and `loss`, why the phone's
    /// location gives none, at `now` and `unix_now` in Unix seconds. A position starts the keep
    /// around it; with none the keep words `loss`, and ends once the wait has passed.
    pub(crate) fn located(
        &mut self,
        here: Option<(f64, f64)>,
        loss: Option<FeedLoss>,
        (now, unix_now): (Instant, i64),
    ) {
        let Keep::Locating(locating) = &mut self.keep else { return };
        let meters = locating.meters();
        if let Some((plan, at)) = placed(here, meters).zip(here) {
            let label = locating.label();
            self.keep = self.start(plan, label, (at, meters, unix_now));
        } else if !locating.waits(loss, now) {
            self.keep = Keep::Idle;
            self.told = Some(TextLine::new(words::STREETS_NO_POSITION, Tone::Warning));
        }
    }

    /// Whether a keep waits for a position.
    pub(crate) const fn locating(&self) -> bool {
        matches!(self.keep, Keep::Locating(_))
    }

    /// The operator's CANCEL: a keep waiting or running ends, and its order leaves the model.
    pub(crate) fn cancel(&mut self) {
        if matches!(self.keep, Keep::Idle) {
            return;
        }
        self.keep = Keep::Idle;
        self.told = Some(TextLine::new(words::STREETS_CANCELED, Tone::Hint));
    }

    /// The phone kept `tiles` and `bytes` of order `id`.
    pub(crate) fn progress(&mut self, id: u64, tiles: u32, bytes: u64) {
        if let Keep::Running(running) = &mut self.keep
            && running.id == id
        {
            running.reported = Some((tiles, bytes));
        }
    }

    /// The phone's download of order `id` ended with `end`.
    pub(crate) fn ended(&mut self, id: u64, end: StreetsEnd) {
        let Keep::Running(running) = &self.keep else { return };
        if running.id != id {
            return;
        }
        let told = match end {
            StreetsEnd::Kept => TextLine::new(
                words::streets_kept(running.plan.tiles, running.plan.top_zoom, &running.label),
                Tone::Ok,
            ),
            StreetsEnd::Capped => {
                let kept = running.reported.map_or(0, |(tiles, _)| tiles);
                TextLine::new(words::streets_capped(kept, running.plan.tiles), Tone::Hint)
            }
            StreetsEnd::Failed(StreetsFault::Network) => {
                TextLine::new(words::streets_unfetched(self.host), Tone::Warning)
            }
            StreetsEnd::Failed(StreetsFault::Storage) => {
                TextLine::new(words::streets_unsaved(self.host), Tone::Fault)
            }
        };
        self.keep = Keep::Idle;
        self.told = Some(told);
    }

    /// The phone reports every area it holds.
    pub(crate) fn held(&mut self, held: Vec<StreetsHeld>) {
        self.held = held;
    }

    /// The keep's model, around `here`, worded in `units`, at `unix_now` in Unix seconds.
    pub(crate) fn model(
        &self,
        here: Option<(f64, f64)>,
        units: Units,
        unix_now: i64,
    ) -> StreetsKeepModel {
        let distance = units.distance;
        let radii = KeepRadius::ALL
            .iter()
            .map(|&radius| {
                let estimate = match placed(here, radius.meters(distance)) {
                    Some(plan) => words::streets_estimate(plan.top_zoom, plan.tiles),
                    None => words::streets_size_later(self.host),
                };
                StreetsChoice { radius, label: words::keep_radius(radius, distance), estimate }
            })
            .collect();
        let (progress, order) = match &self.keep {
            Keep::Idle => (None, None),
            Keep::Locating(locating) => (Some(locating.progress(self.host)), None),
            Keep::Running(running) => (Some(running.progress()), Some(running.order())),
        };
        let mut newest: Vec<&StreetsHeld> = self.held.iter().collect();
        newest.sort_by_key(|held| std::cmp::Reverse((held.kept_unix, held.id)));
        let areas = newest
            .into_iter()
            .map(|held| {
                let line = words::streets_area(held, here, distance, unix_now);
                StreetsArea { id: held.id, line: TextLine::new(line, Tone::Hint) }
            })
            .collect();
        let total = (!self.held.is_empty()).then(|| {
            let bytes = self.held.iter().map(|held| held.bytes).sum();
            TextLine::new(words::streets_total(self.held.len(), bytes), Tone::Hint)
        });
        let next = here.filter(|_| self.streets_on).map(|(lat, lon)| {
            let placed = place(&self.centers(), lat, lon);
            TextLine::new(words::streets_next(placed, &self.held, unix_now), Tone::Hint)
        });
        StreetsKeepModel { radii, progress, told: self.told.clone(), total, areas, next, order }
    }

    /// The areas' centers, as the placement rule takes them.
    fn centers(&self) -> Vec<KeptCenter> {
        self.held.iter().map(StreetsHeld::center).collect()
    }

    /// `plan`'s keep around `at`, of `meters`, from `unix_now`, under the next id, placed among
    /// the areas held.
    fn start(
        &mut self,
        plan: StreetsPlan,
        label: String,
        ((lat, lon), meters, unix_now): ((f64, f64), f64, i64),
    ) -> Keep {
        self.ids += 1;
        let replaces = match place(&self.centers(), lat, lon) {
            Placement::Add => None,
            Placement::Replace { id, .. } => Some(id),
        };
        let record = Record { lat, lon, meters, kept_unix: unix_now, replaces };
        Keep::Running(Running { id: self.ids, plan, record, label, reported: None })
    }
}

impl Running {
    /// How far it has come: `starting` until the phone first reports.
    fn progress(&self) -> KeepProgress {
        let of = self.plan.tiles;
        match self.reported {
            None => KeepProgress { on: 0, of, line: words::KEEP_STARTING.to_owned() },
            Some((tiles, bytes)) => {
                KeepProgress { on: tiles, of, line: words::streets_progress(tiles, of, bytes) }
            }
        }
    }

    /// The download the phone runs.
    fn order(&self) -> StreetsOrder {
        let (plan, record) = (&self.plan, self.record);
        StreetsOrder {
            id: self.id,
            lat: record.lat,
            lon: record.lon,
            meters: record.meters,
            kept_unix: record.kept_unix,
            replaces: record.replaces,
            south: plan.south,
            west: plan.west,
            north: plan.north,
            east: plan.east,
            min_zoom: plan.min_zoom,
            top_zoom: plan.top_zoom,
            tiles: plan.tiles,
            max_bytes: STREETS_BYTE_CAP,
            parallel: STREETS_PARALLEL,
        }
    }
}

/// The plan of `meters` around `here`, when it can be planned.
fn placed(here: Option<(f64, f64)>, meters: f64) -> Option<StreetsPlan> {
    here.and_then(|(lat, lon)| StreetsPlan::new(lat, lon, meters))
}

#[cfg(test)]
mod tests {
    use wartui_app::openfreemap::MERCATOR_LAT;

    use super::*;

    /// Meters in a mile.
    const MILE_M: f64 = 1_609.344;

    /// The radius in meters, the latitude, then the top zoom and the total each plan holds at
    /// 0° E. Worked by hand from the slippy-map formulas.
    const TABLE: [(f64, f64, u8, u32); 24] = [
        (80_000.0, 0.0, 13, 1_665),
        (80_000.0, 37.0, 13, 2_475),
        (80_000.0, 50.0, 12, 949),
        (80_000.0, 60.0, 12, 1_611),
        (160_000.0, 0.0, 12, 1_661),
        (160_000.0, 37.0, 12, 2_447),
        (160_000.0, 50.0, 11, 993),
        (160_000.0, 60.0, 11, 1_575),
        (400_000.0, 0.0, 11, 2_469),
        (400_000.0, 37.0, 10, 985),
        (400_000.0, 50.0, 10, 1_439),
        (400_000.0, 60.0, 10, 2_453),
        (50.0 * MILE_M, 0.0, 13, 1_665),
        (50.0 * MILE_M, 37.0, 13, 2_517),
        (50.0 * MILE_M, 50.0, 12, 949),
        (50.0 * MILE_M, 60.0, 12, 1_611),
        (100.0 * MILE_M, 0.0, 12, 1_661),
        (100.0 * MILE_M, 37.0, 12, 2_447),
        (100.0 * MILE_M, 50.0, 11, 993),
        (100.0 * MILE_M, 60.0, 11, 1_627),
        (250.0 * MILE_M, 0.0, 11, 2_469),
        (250.0 * MILE_M, 37.0, 10, 985),
        (250.0 * MILE_M, 50.0, 10, 1_439),
        (250.0 * MILE_M, 60.0, 10, 2_453),
    ];

    /// The plan's box at each zoom up to `top`, summed.
    fn sum_to(plan: &StreetsPlan, top: u8) -> u64 {
        let area =
            TileBox { south: plan.south, west: plan.west, north: plan.north, east: plan.east };
        (0..=top).map(|zoom| area.tiles_at(zoom)).sum()
    }

    #[test]
    fn streets_plan_picks_highest_top_zoom_within_cap_when_each_radius_and_latitude() {
        for (meters, lat, top_zoom, tiles) in TABLE {
            let plan = StreetsPlan::new(lat, 0.0, meters).expect("a plan");

            assert_eq!((plan.top_zoom, plan.tiles), (top_zoom, tiles), "{meters} m at {lat}°");
            assert_eq!(plan.min_zoom, 0);
            assert!(plan.tiles <= STREETS_TILE_CAP);
            // One zoom more would pass the cap.
            assert!(sum_to(&plan, top_zoom + 1) > u64::from(STREETS_TILE_CAP), "{meters} at {lat}");
        }
    }

    #[test]
    fn streets_plan_counts_each_zoom_when_box_is_at_37_north() {
        // The box of 80 km at 37° N, 0° E, by zoom: worked by hand.
        let plan = StreetsPlan::new(37.0, 0.0, 80_000.0).expect("a plan");
        let totals: Vec<u64> = (10..=14).map(|top| sum_to(&plan, top)).collect();

        assert_eq!(totals, [83, 227, 711, 2_475, 9_281]);
    }

    #[test]
    fn streets_plan_clamps_box_to_mercator_when_near_a_pole() {
        let plan = StreetsPlan::new(84.0, 0.0, 400_000.0).expect("a plan");

        assert_eq!(plan.north, MERCATOR_LAT);
        assert!(plan.south < 84.0);
        assert_eq!((plan.top_zoom, plan.tiles), (8, 1_909));
        // Past Mercator's edge, the box is one row at the edge.
        let past = StreetsPlan::new(89.0, 0.0, 80_000.0).expect("a plan");
        assert_eq!((past.south, past.north), (MERCATOR_LAT, MERCATOR_LAT));
    }

    #[test]
    fn streets_plan_keeps_phone_side_when_box_reaches_antimeridian() {
        let plan = StreetsPlan::new(0.0, 179.5, 80_000.0).expect("a plan");

        assert_eq!(plan.east, 180.0);
        assert!(plan.west > 178.0 && plan.west < 179.5, "{}", plan.west);
        assert_eq!((plan.top_zoom, plan.tiles), (13, 1_323));
        let west = StreetsPlan::new(0.0, -179.5, 80_000.0).expect("a plan");
        assert_eq!(west.west, -180.0);
        assert!(west.east < -178.0);
    }

    #[test]
    fn streets_plan_refuses_when_input_is_not_finite_or_radius_is_not_positive() {
        assert!(StreetsPlan::new(f64::NAN, 0.0, 80_000.0).is_none());
        assert!(StreetsPlan::new(0.0, f64::NAN, 80_000.0).is_none());
        assert!(StreetsPlan::new(0.0, 0.0, f64::NAN).is_none());
        assert!(StreetsPlan::new(0.0, 0.0, f64::INFINITY).is_none());
        assert!(StreetsPlan::new(0.0, 0.0, 0.0).is_none());
        assert!(StreetsPlan::new(0.0, 0.0, -1.0).is_none());
        assert!(StreetsPlan::new(91.0, 0.0, 80_000.0).is_none());
    }

    #[test]
    fn streets_plan_debug_prints_no_coordinate_when_formatted() {
        let plan = StreetsPlan::new(37.123_45, 0.678_91, 80_000.0).expect("a plan");

        let shown = format!("{plan:?}");

        let (top_zoom, tiles) = (plan.top_zoom, plan.tiles);
        let only =
            format!("StreetsPlan {{ min_zoom: 0, top_zoom: {top_zoom}, tiles: {tiles}, .. }}");
        assert_eq!(shown, only);
    }
}
