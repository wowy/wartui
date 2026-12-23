//! Save for offline: the streets and the WDGWars territories around the map's center, fetched
//! before a drive, since the Pager rarely has a network on one.
//!
//! [`Run`] is pure: the loop holds it, runs the jobs it returns on blocking threads
//! ([`keep_streets`], `wartui_app::territory::step::keep`), and hands back what they report. The
//! plan ([`StreetsPlan`]) is pure too, so a test reads its zooms and order without a network.
//!
//! **OpenFreeMap's terms set the streets' limits** (`wartui_app::openfreemap`, which quotes them):
//! one keep is one download the operator started, of at most [`TILE_CAP`] tiles and [`BYTE_CAP`]
//! bytes, sent with wartui's User-Agent, made with at most [`PARALLEL`] requests at once. So the
//! keep runs [`KEEP_PARALLEL`] requests at once, beside the map's own fetch: four at most, the
//! terms' limit. Nothing retries a tile, and a host that refuses is not asked on:
//!
//! - A request that reaches no host ends the keep.
//! - A tile answered [`REFUSING`] (429, 403, 401) ends it refused at once.
//! - A tile not found, a 5xx, a body cut short, or an answer that does not read as a tile
//!   ([`mvt::check`]) is skipped and counted. [`FAILED_IN_A_ROW`] in a row, as they come back, end
//!   the keep refused: a captive portal answers every tile with its own page and a 200.
//!
//! **One thread hands out the tiles and writes them** ([`keep_streets`]); its workers only fetch
//! and check. So every save goes through the guard one at a time, and the counts, the byte cap and
//! each end are decided in one place. A tile is handed out only while the bytes kept, and the
//! largest tile so far for it and each tile in flight, fit under the byte cap; a tile that would
//! pass the cap all the same is dropped, not kept: an area never holds more. Cancel is read before
//! each tile, so nothing new starts once canceled. Once the keep ends, nothing more is handed out,
//! and what comes back from requests in flight is dropped. The first request goes alone, since it
//! asks for the TileJSON too (`crate::streets::fetch`). Tiles are handed out in the plan's order,
//! but come back as they are answered, so a keep cut short may lack a few tiles before its last.
//!
//! **A keep adds an area or replaces one** (`wartui_app::openfreemap::place`, which says why):
//! it replaces the area whose center lies within a quarter of its radius, else adds one while
//! fewer than [`KEPT_AREAS`] are kept, else replaces the oldest. The Keep page reads the areas
//! ([`survey`]) and says which before the press, and the keep carries the area it replaces, or that
//! it adds one, and its record ([`StreetsAsk`]). An add's id is not read from the survey: the promote
//! takes it from the areas' directory itself (`crate::streets::kept::Target`), so a survey that
//! missed an area never lands a keep on it. Only a keep that ends kept or at the byte cap, with at
//! least one tile kept, takes the area's place (`crate::streets::kept::promote`); any other leaves
//! every area as it was.
//!
//! **A keep refuses to start without room for a capture beside it**: with the free space on the
//! streets' disk known and under [`ROOM_NEEDED`], a capture's reserve (`wartui_core::space::RESERVE`)
//! and one keep's [`BYTE_CAP`], it ends [`End::NoRoom`] before it writes, and the Keep page says
//! so before the press. A keep then never takes the room a capture needs to start.
//!
//! **A tile the Pager holds fresh is not fetched again.** A copy in a kept area, the newest first,
//! else in the saved tiles, no older than the map's refresh age
//! (`crate::streets::cache::REFRESH_AGE`), non-empty and readable, is linked into the keep's
//! directory, else copied with its modified time, so its age carries over and it is refreshed when
//! the map would refresh it. So areas that overlap share their tiles' storage. A copy is not
//! checked again: the saved tiles hold only tiles that decoded, and the kept areas only tiles that
//! passed [`mvt::check`], and a copy that does not decode as the map reads it falls through to the
//! next (`crate::streets::read`). It goes through the same guard as a save, so streets turned off
//! mid-keep still leave nothing. Its bytes count against the cap with the fetched ones, as the area
//! holds both: a capped keep repeated stops at the same tile with no request. The Keep page counts the tiles to fetch ([`streets_to_fetch`]). Only a keep
//! that replaces the area near it can be up to date, when that area holds the whole plan fresh
//! ([`streets_unkept`]): a saved tile is not kept until a keep links it in, since the cache's trim
//! may take it, and a keep that adds an area or replaces the oldest has a new area to fill. Up to
//! date, with no territory request due, A has nothing to start (`crate::ui`).
//!
//! **The plan holds the zooms the map draws** ([`ZOOMS`]: tile zooms 8 to 13, view zooms 9 to 14),
//! over the circle's bounding box, clamped to Web Mercator's latitudes and never across the
//! antimeridian, as the phone's is (`wartui_app::openfreemap::TileBox`). The top zoom falls until
//! the plan fits [`TILE_CAP`], so a wider radius keeps less detail. Its tiles go lower zooms first,
//! and within a zoom nearest the center first, so a keep stopped early holds the whole area at
//! the zooms that draw it from afar, and the center's detail.
//!
//! **The territories go first, then the streets.** The territories are a few requests and the
//! streets thousands, so the territories are kept even when the streets stop at the byte cap. They
//! go through `wartui_app::territory::step::keep`, the phone's job, for the whole circle
//! (`wartui_app::territory::KeepPlan`), and only with a WDGWars key and the `territories` row on.
//! While they wait or run, the map's own territory fetch waits (`crate::territory`), so WDGWars
//! sees one request at a time. Any failure of theirs ends the keep: with no network, the streets
//! would fail too.
//!
//! **A keep runs whatever the screen**, until it ends or the app exits. A keep the app's exit cuts
//! short leaves its tiles apart from the kept areas, which the next keep removes
//! (`crate::streets::kept`).
//!
//! **A keep logs one line as it starts and one as it ends**, with its counts, what it does to the
//! areas and how it ended ([`started_line`], [`ended_line`]): never its center, a box or a tile.
//! Each request logs the streets' and the territories' own lines, by kind and host.
//! [`StreetsPlan`]'s, [`Survey`]'s and [`AreaNow`]'s `Debug` print counts alone, and [`Run`] and the
//! jobs' asks have none.

use std::fmt;
use std::fs::{self, File, FileTimes, OpenOptions};
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

use wartui_app::disk::DiskSpace;
use wartui_app::openfreemap::{KeptCenter, PARALLEL, Placement, TileBox, distance_m, top_zoom};
use wartui_app::territory::FetchError;
use wartui_app::territory::step::{KeepAsk, KeepOutcome, KeepReport};
use wartui_core::space::{FreeSpace, RESERVE};

pub use wartui_app::openfreemap::{BYTE_CAP, KEPT_AREAS, TILE_CAP};

use crate::map::{World, street_zoom};
use crate::streets::fetch::Failure as TileFailure;
use crate::streets::fetch::{Request, Why};
use crate::streets::kept::{Record, Target};
use crate::streets::{Client, Guard, TileId, cache, kept, mvt};
use crate::territory::Failure;

/// The tile zooms a keep holds: those the map draws, one below each view zoom.
pub const ZOOMS: RangeInclusive<u8> =
    street_zoom(*crate::map::ZOOMS.start())..=street_zoom(*crate::map::ZOOMS.end());

/// The tile statuses that refuse the keep itself, not one tile: too many requests, forbidden and
/// unauthorized. The keep ends at the first, as asking on would be asking a host that said stop.
pub const REFUSING: [u16; 3] = [429, 403, 401];

/// How many tiles in a row may fail before the keep ends refused: not found, a 5xx, a body cut
/// short, or an answer that is no tile. A lone failure is skipped; a run says the host, or a portal
/// in front of it, answers no tile at all.
pub const FAILED_IN_A_ROW: u32 = 3;

/// How many requests a keep makes at once: the terms' [`PARALLEL`], less one for the map's own
/// fetch, which can run beside it.
pub const KEEP_PARALLEL: u32 = PARALLEL - 1;

/// How often a running keep's progress reaches the loop at most, so the map is not painted again
/// for every tile.
pub const PROGRESS_EVERY: Duration = Duration::from_secs(1);

/// The free space a keep needs on the streets' disk to start: a capture's reserve, and one keep's
/// [`BYTE_CAP`] beside it.
pub const ROOM_NEEDED: u64 = RESERVE + BYTE_CAP;

/// The street tiles one keep fetches, in the order it fetches them. Its `Debug` prints the zooms and
/// the tile count alone.
#[derive(Clone)]
pub struct StreetsPlan {
    tiles: Vec<TileId>,
    top: u8,
}

impl fmt::Debug for StreetsPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreetsPlan")
            .field("zooms", &(*ZOOMS.start()..=self.top))
            .field("tiles", &self.tiles.len())
            .finish()
    }
}

impl StreetsPlan {
    /// The plan for the circle of `meters` around `center`, or `None` for one that cannot be
    /// planned, or whose lowest zoom alone passes [`TILE_CAP`].
    #[must_use]
    pub fn new(center: World, meters: f64) -> Option<Self> {
        let (area, top, _) = sized(center, meters)?;
        let mut tiles = Vec::new();
        for z in *ZOOMS.start()..=top {
            let side = crate::map::WORLD_WIDTH >> z;
            let mut zoom: Vec<(i128, TileId)> = Vec::new();
            for y in area.rows(z) {
                for x in area.columns(z) {
                    let tile = TileId { z, x, y };
                    let dx = i64::from(x) * side + side / 2 - center.x;
                    let dy = i64::from(y) * side + side / 2 - center.y;
                    let far = i128::from(dx) * i128::from(dx) + i128::from(dy) * i128::from(dy);
                    zoom.push((far, tile));
                }
            }
            // Ties by place, north to south then west to east, so the order is total.
            zoom.sort_by_key(|&(far, tile)| (far, tile.y, tile.x));
            tiles.extend(zoom.into_iter().map(|(_, tile)| tile));
        }
        Some(Self { tiles, top })
    }

    /// The tiles, in the order a keep fetches them: by zoom, then nearest the center first.
    #[must_use]
    pub fn tiles(&self) -> &[TileId] {
        &self.tiles
    }

    /// The highest tile zoom it holds.
    #[must_use]
    pub const fn top_zoom(&self) -> u8 {
        self.top
    }
}

/// What a keep of the circle of `meters` around `center` takes of the streets: the view zooms it
/// draws, and its tiles. `None` as [`StreetsPlan::new`]. Counts alone, so a frame can word it.
#[must_use]
pub fn streets_size(center: World, meters: f64) -> Option<(RangeInclusive<u8>, u32)> {
    let (_, top, tiles) = sized(center, meters)?;
    Some((*ZOOMS.start() + 1..=top + 1, tiles))
}

/// The box around the circle, the top zoom within the cap, and the tiles to it.
fn sized(center: World, meters: f64) -> Option<(TileBox, u8, u32)> {
    let at = center.point();
    let area = TileBox::around(at.lat, at.lon, meters)?;
    let (top, tiles) = top_zoom(&area, ZOOMS, TILE_CAP)?;
    Some((area, top, tiles))
}

/// What the Keep page reads before a keep: the WDGWars key, the territories' requests, the areas
/// kept and the free space. Its `Debug` prints counts alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Survey {
    /// `wartui.toml` holds a WDGWars key.
    pub keyed: bool,
    /// The requests the territories take, when known: with a key, the row on and the file read.
    pub requests: Option<u32>,
    /// The areas kept, newest first.
    pub areas: Vec<AreaNow>,
    /// The free bytes on the streets' disk, when known.
    pub free: Option<u64>,
    /// The street tiles a keep fetches, those with no fresh copy, when known: the streets'
    /// directory and an area to plan.
    pub fetch: Option<u32>,
    /// The street tiles the area a keep would replace lacks fresh ([`streets_unkept`]), when known:
    /// the streets are up to date only with none.
    pub unkept: Option<u32>,
}

impl Survey {
    /// Whether a keep of the streets has room to start: the free space unknown, or at least
    /// [`ROOM_NEEDED`].
    #[must_use]
    pub fn room(&self) -> bool {
        self.free.is_none_or(|free| free >= ROOM_NEEDED)
    }
}

/// One kept area, as the Keep page and the Saved areas page word it. Its `Debug` prints no center.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AreaNow {
    /// Its id (`crate::streets::kept`).
    pub id: u64,
    /// Its tiles.
    pub tiles: u32,
    /// Their bytes.
    pub bytes: u64,
    /// How long ago the keep ran, as of the survey.
    pub age: Duration,
    /// When the keep ran, in Unix seconds.
    pub kept_unix: i64,
    /// Its radius, in whole meters.
    pub meters: u32,
    /// Its center.
    pub center: World,
}

impl fmt::Debug for AreaNow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AreaNow")
            .field("id", &self.id)
            .field("tiles", &self.tiles)
            .field("bytes", &self.bytes)
            .field("age", &self.age)
            .field("meters", &self.meters)
            .finish_non_exhaustive()
    }
}

impl AreaNow {
    /// `area` as of `now`.
    #[must_use]
    pub fn of(area: &kept::Area, now: SystemTime) -> Self {
        let record = area.record;
        let age = u64::try_from(unix(now).saturating_sub(record.kept_unix)).unwrap_or(0);
        Self {
            id: area.id,
            tiles: area.tiles,
            bytes: area.bytes,
            age: Duration::from_secs(age),
            kept_unix: record.kept_unix,
            meters: record.meters,
            center: record.center,
        }
    }

    /// How far its center lies from `center`, in meters.
    #[must_use]
    pub fn distance_m(&self, center: World) -> f64 {
        let (a, b) = (self.center.point(), center.point());
        distance_m(a.lat, a.lon, b.lat, b.lon)
    }

    /// Whether `center` lies within a quarter of its radius: a keep there replaces it.
    #[must_use]
    pub fn near(&self, center: World) -> bool {
        self.distance_m(center) <= f64::from(self.meters) / 4.0
    }
}

/// What a keep around `center` does to `areas` (`wartui_app::openfreemap::place`).
#[must_use]
pub fn placement(areas: &[AreaNow], center: World) -> Placement {
    let centers: Vec<KeptCenter> = areas
        .iter()
        .map(|area| {
            let at = area.center.point();
            KeptCenter {
                id: area.id,
                lat: at.lat,
                lon: at.lon,
                meters: f64::from(area.meters),
                kept_unix: area.kept_unix,
            }
        })
        .collect();
    let at = center.point();
    wartui_app::openfreemap::place(&centers, at.lat, at.lon)
}

/// Where `placement` keeps: into the area it replaces, or a new one, whose id the promote reads
/// from the areas' directory.
#[must_use]
pub const fn target(placement: Placement) -> Target {
    match placement {
        Placement::Replace { id, .. } => Target::Replace(id),
        Placement::Add => Target::Add,
    }
}

/// `now` in Unix seconds.
#[must_use]
pub fn unix(now: SystemTime) -> i64 {
    let secs = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs());
    i64::try_from(secs).unwrap_or(i64::MAX)
}

/// Read what the Keep page shows for the circle of `meters` around `center`, as of `now`:
/// the territories' requests in the file at `territories` when `keyed`, and the areas kept under
/// the streets' directory `streets` and the free space on its disk. Blocking. A failure to read
/// either is logged by its kind and reads as unknown, or as no area.
#[must_use]
pub fn survey(
    streets: Option<&Path>,
    territories: Option<&Path>,
    (center, meters): (World, f64),
    keyed: bool,
    now: SystemTime,
) -> Survey {
    let requests = territories.filter(|_| keyed).and_then(|path| {
        let at = center.point();
        wartui_app::territory::keep_requests(path, at.lat, at.lon, meters, unix(now))
    });
    let areas = streets.map_or_else(Vec::new, |root| areas_now(root, now));
    // The streets' parent, the state directory, is on the same disk and is there before the first
    // tile is.
    let free = streets.and_then(|root| DiskSpace::holding(root).free_bytes());
    let plan = streets.and_then(|root| StreetsPlan::new(center, meters).map(|plan| (root, plan)));
    let fetch = plan.as_ref().map(|(root, plan)| streets_to_fetch(root, plan, now));
    let placed = placement(&areas, center);
    let unkept = plan.as_ref().map(|(root, plan)| streets_unkept(root, plan, placed, now));
    Survey { keyed, requests, areas, free, fetch, unkept }
}

/// The areas kept under the streets' directory `root` as of `now`, newest first. Blocking. A
/// failure to list them is logged by its kind and reads as none.
#[must_use]
pub fn areas_now(root: &Path, now: SystemTime) -> Vec<AreaNow> {
    match kept::areas(root) {
        Ok(areas) => areas.iter().map(|area| AreaNow::of(area, now)).collect(),
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "reading the streets kept for offline use");
            Vec::new()
        }
    }
}

/// Which part of a keep runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// It waits for the map's own territory fetch to end.
    Starting,
    /// The territories.
    Territories,
    /// The streets.
    Streets,
}

/// How far a running keep has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// The part that runs.
    pub part: Part,
    /// The requests or tiles done.
    pub on: u32,
    /// The requests or tiles it makes; 0 while the territories plan.
    pub of: u32,
}

/// The site a failure is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    /// WDGWars, for the territories.
    Territories,
    /// The street tiles' host.
    Streets,
}

/// How a keep ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Everything planned was asked for: `tiles` street tiles kept, when the streets were kept,
    /// and the territories, when they were.
    Kept {
        /// The street tiles kept, or `None` with the streets off.
        tiles: Option<u32>,
        /// The territories were kept.
        territories: bool,
    },
    /// The streets stopped at [`BYTE_CAP`], `tiles` of the `of` planned kept.
    Capped {
        /// The tiles kept.
        tiles: u32,
        /// The tiles planned.
        of: u32,
    },
    /// The streets' disk has less free than [`ROOM_NEEDED`]: nothing was asked for.
    NoRoom,
    /// A request reached no host: no network, or the host is down.
    Unreached,
    /// WDGWars refused the key.
    KeyRefused,
    /// A site answered otherwise than a keep expects.
    Refused(Site),
    /// What was fetched could not be saved on the Pager.
    Unsaved,
    /// A job's thread ended before it reported.
    Stopped,
    /// The operator canceled it, or turned the streets off.
    Canceled,
}

impl End {
    /// Whether it put its area in place: ended kept or capped with a tile kept.
    #[must_use]
    pub const fn kept_streets(self) -> bool {
        matches!(self, Self::Kept { tiles: Some(1..), .. } | Self::Capped { tiles: 1.., .. })
    }
}

/// How the territories' part ended, as a keep's end, or `None` when they were kept.
#[must_use]
pub fn territory_end(outcome: &KeepOutcome) -> Option<End> {
    match outcome {
        KeepOutcome::Kept { .. } => None,
        KeepOutcome::Canceled | KeepOutcome::Failed(FetchError::Canceled) => Some(End::Canceled),
        KeepOutcome::Failed(FetchError::Store(_)) => Some(End::Unsaved),
        KeepOutcome::Failed(error) => Some(match Failure::of(error) {
            Some(Failure::Unreached) => End::Unreached,
            Some(Failure::KeyRefused) => End::KeyRefused,
            Some(Failure::Failed) => End::Refused(Site::Territories),
            None => End::Canceled,
        }),
        KeepOutcome::Stopped => Some(End::Stopped),
    }
}

/// What the streets' part asks for. No `Debug`: it holds the plan's tiles and the area's center.
pub struct StreetsAsk {
    plan: StreetsPlan,
    guard: Guard,
    cancel: Arc<AtomicBool>,
    /// The area it keeps into, and the record it writes there.
    area: (Target, Record),
}

impl StreetsAsk {
    /// A keep of `plan`, writing through `guard`, which reads `cancel` before each request, into
    /// the area `area.0` ([`target`]) with the record `area.1`.
    #[must_use]
    pub const fn new(
        plan: StreetsPlan,
        guard: Guard,
        cancel: Arc<AtomicBool>,
        area: (Target, Record),
    ) -> Self {
        Self { plan, guard, cancel, area }
    }
}

/// The record a keep of `plan` around `center`, of `meters`, started at `now`, writes for its
/// area.
#[must_use]
pub fn record(plan: &StreetsPlan, (center, meters): (World, f64), now: SystemTime) -> Record {
    Record {
        center,
        // Whole meters, as the Pager's radii are.
        meters: meters.round().clamp(0.0, f64::from(u32::MAX)) as u32,
        of: u32::try_from(plan.tiles.len()).unwrap_or(u32::MAX),
        top_zoom: plan.top,
        kept_unix: unix(now),
    }
}

/// How the streets' part ended, and what it took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreetsReport {
    /// How it ended: [`End::Kept`] or [`End::Capped`] when its area was put in place.
    pub end: End,
    /// The tiles kept, those reused among them.
    pub kept: u32,
    /// The tiles kept from a fresh copy the Pager held, with no request.
    pub reused: u32,
    /// The tiles the host refused or sent broken, skipped.
    pub skipped: u32,
    /// The bytes of the kept tiles as saved, reused or fetched: never more than the cap.
    pub bytes: u64,
}

/// A fresh copy of `tile` the Pager holds as of `now`, which a keep uses in place of a request:
/// in the kept areas' directories `areas` first, newest first, then in the saved tiles under the
/// streets' directory `root`. Fresh is no older than [`cache::REFRESH_AGE`], as the map reads it,
/// non-empty and readable. Its path and size. Not checked again: each store holds only tiles
/// checked as they were saved (the module's `//!`).
fn fresh_copy(
    (root, areas): (&Path, &[PathBuf]),
    tile: TileId,
    now: SystemTime,
) -> Option<(PathBuf, u64)> {
    areas.iter().find_map(|area| fresh_in(area, tile, now)).or_else(|| fresh_in(root, tile, now))
}

/// The kept areas' directories under the streets' directory `root`, newest first. A failure to
/// list them is logged by its kind and reads as none.
fn area_dirs(root: &Path) -> Vec<PathBuf> {
    match kept::listed(root) {
        Ok(listed) => listed.into_iter().map(|(id, _)| kept::area_dir(root, id)).collect(),
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "listing the streets kept for offline use");
            Vec::new()
        }
    }
}

/// A fresh copy of `tile` in the tiles under `dir` as of `now`, as [`fresh_copy`] reads one.
fn fresh_in(dir: &Path, tile: TileId, now: SystemTime) -> Option<(PathBuf, u64)> {
    let path = cache::path(dir, tile);
    let meta = File::open(&path).and_then(|file| file.metadata()).ok()?;
    let modified = meta.modified().ok()?;
    let fresh = now.duration_since(modified).map_or(true, |age| age <= cache::REFRESH_AGE);
    (meta.is_file() && meta.len() > 0 && fresh).then_some((path, meta.len()))
}

/// The tiles of `plan` a keep fetches as of `now`: those with no fresh copy under the streets'
/// directory `root`. Blocking.
#[must_use]
pub fn streets_to_fetch(root: &Path, plan: &StreetsPlan, now: SystemTime) -> u32 {
    let areas = area_dirs(root);
    let due = plan.tiles.iter().filter(|&&tile| fresh_copy((root, &areas), tile, now).is_none());
    u32::try_from(due.count()).unwrap_or(u32::MAX)
}

/// The tiles of `plan` the area a keep `placed` so would replace lacks fresh as of `now`, a saved
/// copy or not: with none, that area is up to date. Only the area near the keep's center is read.
/// A keep that adds an area, or replaces the oldest, lacks every tile. The saved tiles do not
/// count, since their trim may take them on a drive. Blocking.
#[must_use]
pub fn streets_unkept(root: &Path, plan: &StreetsPlan, placed: Placement, now: SystemTime) -> u32 {
    let unkept = match placed {
        Placement::Replace { id, why: wartui_app::openfreemap::Why::Near } => {
            let area = kept::area_dir(root, id);
            plan.tiles.iter().filter(|&&tile| fresh_in(&area, tile, now).is_none()).count()
        }
        Placement::Replace { .. } | Placement::Add => plan.tiles.len(),
    };
    u32::try_from(unkept).unwrap_or(u32::MAX)
}

/// Put the copy at `from` at `to`: a hard link, else a copy whose modified time is the original's,
/// so its age carries over either way. Not synced, as a keep's tiles are not
/// (`crate::streets::kept`).
fn place(from: &Path, to: &Path) -> io::Result<()> {
    let parent = to.parent().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(parent)?;
    if fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    let modified = fs::metadata(from)?.modified()?;
    let partial = to.with_extension("pbf.part");
    fs::copy(from, &partial)?;
    let file = OpenOptions::new().write(true).open(&partial)?;
    file.set_times(FileTimes::new().set_modified(modified))?;
    drop(file);
    fs::rename(&partial, to)
}

/// The streets' part: keep `ask`'s tiles into a keep's own directory under the streets' directory
/// `root`, as of `now`, and make them `ask`'s area once all were asked for or the bytes reached
/// `byte_cap` ([`BYTE_CAP`] but in a test). With `free`, the free bytes on the streets' disk, known
/// and under [`ROOM_NEEDED`], it ends [`End::NoRoom`] at once. A tile with a fresh copy on the
/// Pager is linked in from it ([`streets_to_fetch`]); any other is fetched through `client`, up to
/// [`KEEP_PARALLEL`] at once. Blocking. `progress` runs first with none of the tiles to fetch done,
/// then after each tile with those done, kept or skipped, and the tiles to fetch. Logs counts and a
/// failure's kind and host alone.
pub fn keep_streets(
    root: &Path,
    client: &Client,
    ask: &StreetsAsk,
    (byte_cap, free, now): (u64, Option<u64>, SystemTime),
    mut progress: impl FnMut(u32, u32),
) -> StreetsReport {
    let mut report = StreetsReport { end: End::Canceled, kept: 0, reused: 0, skipped: 0, bytes: 0 };
    if free.is_some_and(|free| free < ROOM_NEEDED) {
        tracing::warn!(free, needed = ROOM_NEEDED, "no room to keep the streets for offline use");
        report.end = End::NoRoom;
        return report;
    }
    let next = kept::next(root);
    let mut began = Ok(());
    if ask.cancel.load(Ordering::Relaxed) || !ask.guard.write(root, || began = kept::begin(root)) {
        return report;
    }
    if let Err(error) = began {
        tracing::warn!(kind = %error.kind(), "making room to keep the streets for offline use");
        report.end = End::Unsaved;
        return report;
    }
    let due = streets_to_fetch(root, &ask.plan, now);
    progress(0, due);
    let mut keeping = Keeping {
        root,
        next,
        ask,
        byte_cap,
        now,
        of: u32::try_from(ask.plan.tiles.len()).unwrap_or(u32::MAX),
        report,
        largest: 0,
        failed_in_a_row: 0,
    };
    let (jobs, queue) = mpsc::channel::<TileId>();
    let queue = Mutex::new(queue);
    let (answers, answered) = mpsc::channel::<Fetched>();
    // The workers log through the subscriber the keep's thread has.
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let end = std::thread::scope(|scope| {
        for _ in 0..KEEP_PARALLEL {
            let (queue, answers, dispatch) = (&queue, answers.clone(), dispatch.clone());
            scope.spawn(move || {
                tracing::dispatcher::with_default(&dispatch, || {
                    fetch_tiles(client, queue, &answers)
                });
            });
        }
        drop(answers);
        let end = keeping.run(&jobs, &answered, |report| {
            progress(report.kept - report.reused + report.skipped, due);
        });
        // The queue closes: each worker returns once its request is answered.
        drop(jobs);
        end
    });
    let mut report = keeping.report;
    report.end = match end {
        // No tile kept is nothing to put in place of the last keep.
        End::Kept { .. } | End::Capped { .. } if report.kept == 0 => End::Refused(Site::Streets),
        End::Kept { .. } => End::Kept { tiles: Some(report.kept), territories: false },
        other => other,
    };
    let mut done = Ok(());
    let (target, record) = ask.area;
    let written = if report.end.kept_streets() {
        ask.guard.write(root, || {
            done = kept::write_record(root, &record).and_then(|()| kept::promote(root, target));
        })
    } else {
        ask.guard.write(root, || done = kept::discard(root))
    };
    if !written {
        // The streets turned off: their clear took the keep's tiles.
        report.end = End::Canceled;
    } else if let Err(error) = done {
        tracing::warn!(kind = %error.kind(), "putting the streets kept for offline use in place");
        if report.end.kept_streets() {
            report.end = End::Unsaved;
        }
    }
    report
}

/// What a worker hands back for a tile.
struct Fetched {
    tile: TileId,
    /// The body and the host that sent it, once the body reads as a tile ([`mvt::check`]).
    answer: Result<(Vec<u8>, String), TileFailure>,
    /// The body's bytes, whether or not it reads as a tile: 0 with none.
    size: u64,
    /// How long the request took.
    took: Duration,
}

/// Fetch and check each tile `queue` hands out through `client`, and send what came back to
/// `answers`, until the queue closes: a keep's worker.
fn fetch_tiles(
    client: &Client,
    queue: &Mutex<mpsc::Receiver<TileId>>,
    answers: &mpsc::Sender<Fetched>,
) {
    loop {
        let next = queue.lock().map_err(drop).and_then(|queue| queue.recv().map_err(drop));
        let Ok(tile) = next else { return };
        let began = Instant::now();
        let (answer, size) = match client.tile(tile) {
            Ok((body, host)) => {
                let size = body.len() as u64;
                // As the map's fetch: an answer that is no tile, such as a captive portal's page,
                // is never saved.
                let answer = match mvt::check(&body) {
                    Ok(()) => Ok((body, host)),
                    Err(_) => Err(TileFailure { request: Request::Tile, host, why: Why::NotATile }),
                };
                (answer, size)
            }
            Err(failure) => (Err(failure), 0),
        };
        if answers.send(Fetched { tile, answer, size, took: began.elapsed() }).is_err() {
            return;
        }
    }
}

/// A streets' keep under way, on the thread that hands out its tiles and writes them.
struct Keeping<'a> {
    root: &'a Path,
    /// The keep's own directory.
    next: PathBuf,
    ask: &'a StreetsAsk,
    byte_cap: u64,
    now: SystemTime,
    /// The tiles planned.
    of: u32,
    report: StreetsReport,
    /// The largest tile so far, as fetched or saved.
    largest: u64,
    failed_in_a_row: u32,
}

/// How a fresh copy's link went.
enum Linked {
    Kept,
    /// Gone since it was found, as a trim may take it: fetched instead.
    Gone,
    /// The streets turned off.
    Dropped,
}

impl Keeping<'_> {
    /// Hand out the plan's tiles in order to `jobs` and take what `answered` brings back, until
    /// every tile was asked for or the keep ends: how it ended, its tiles not counted yet in a
    /// [`End::Kept`]. `progress` runs after each tile.
    fn run(
        &mut self,
        jobs: &mpsc::Sender<TileId>,
        answered: &mpsc::Receiver<Fetched>,
        mut progress: impl FnMut(&StreetsReport),
    ) -> End {
        let areas = area_dirs(self.root);
        let mut tiles = self.ask.plan.tiles.iter().copied();
        // The next tile to hand out, and its fresh copy, once looked for.
        let mut pending: Option<(TileId, Option<(PathBuf, u64)>)> = None;
        let mut in_flight: u64 = 0;
        // One request until the first answer, which brings the TileJSON with it.
        let mut parallel: u64 = 1;
        let mut ended: Option<End> = None;
        loop {
            while ended.is_none() {
                if self.ask.cancel.load(Ordering::Relaxed) {
                    ended = Some(End::Canceled);
                    break;
                }
                if pending.is_none() {
                    let Some(tile) = tiles.next() else { break };
                    pending = Some((tile, fresh_copy((self.root, &areas), tile, self.now)));
                }
                let Some((tile, copy)) = pending.as_mut() else { break };
                let tile = *tile;
                // Room for this tile and those in flight, by the largest tile so far; else wait
                // for those in flight, or with none, stop before it.
                let reserved = self.report.bytes + in_flight * self.largest;
                let size = copy.as_ref().map_or(self.largest, |&(_, size)| size.max(self.largest));
                if reserved + size > self.byte_cap {
                    if in_flight == 0 {
                        ended = Some(self.capped());
                    }
                    break;
                }
                if let Some((from, size)) = copy.take() {
                    match self.link(&from, size, tile) {
                        Linked::Kept => {
                            pending = None;
                            progress(&self.report);
                            continue;
                        }
                        Linked::Gone => {}
                        Linked::Dropped => {
                            ended = Some(End::Canceled);
                            break;
                        }
                    }
                }
                if in_flight >= parallel {
                    break;
                }
                if jobs.send(tile).is_err() {
                    ended = Some(End::Stopped);
                    break;
                }
                in_flight += 1;
                pending = None;
            }
            if in_flight == 0 {
                return ended.unwrap_or(End::Kept { tiles: None, territories: false });
            }
            // Every worker gone before it answered.
            let Ok(fetched) = answered.recv() else { return End::Stopped };
            in_flight -= 1;
            parallel = u64::from(KEEP_PARALLEL);
            // Once the keep has ended, what was in flight is dropped.
            if ended.is_none() {
                ended = self.answered(fetched);
                if ended.is_none() {
                    progress(&self.report);
                }
            }
        }
    }

    /// The keep stops at the cap, with the tiles kept so far.
    const fn capped(&self) -> End {
        End::Capped { tiles: self.report.kept, of: self.of }
    }

    /// Link `tile`'s fresh copy at `from`, of `size` bytes, into the keep's directory.
    fn link(&mut self, from: &Path, size: u64, tile: TileId) -> Linked {
        let mut placed = Ok(());
        let to = cache::path(&self.next, tile);
        if !self.ask.guard.write(self.root, || placed = place(from, &to)) {
            return Linked::Dropped;
        }
        match placed {
            Ok(()) => {
                self.report.kept += 1;
                self.report.reused += 1;
                self.report.bytes += size;
                self.largest = self.largest.max(size);
                Linked::Kept
            }
            Err(error) => {
                tracing::debug!(kind = %error.kind(), "a street tile was not reused");
                Linked::Gone
            }
        }
    }

    /// A worker brought back `fetched`: save its tile, or count its failure. How the keep ends
    /// with it, if it does.
    fn answered(&mut self, fetched: Fetched) -> Option<End> {
        let Fetched { tile, answer, size, took } = fetched;
        self.largest = self.largest.max(size);
        let failure = match answer {
            Ok((body, _)) => {
                let room = self.byte_cap.saturating_sub(self.report.bytes);
                match save(self.root, (&self.next, room), &self.ask.guard, tile, &body, self.now) {
                    Save::Written(saved) => {
                        self.report.kept += 1;
                        self.report.bytes += saved;
                        self.largest = self.largest.max(saved);
                    }
                    // Dropped, not saved: the area stays within the cap.
                    Save::Full => return Some(self.capped()),
                    Save::Dropped => return Some(End::Canceled),
                    Save::Failed => return Some(End::Unsaved),
                }
                tracing::debug!(
                    bytes = size,
                    fetched_ms = took.as_millis(),
                    "kept a street tile for offline use"
                );
                self.failed_in_a_row = 0;
                return None;
            }
            Err(failure) => failure,
        };
        match (failure.request, failure.why) {
            (_, Why::Unreached | Why::TimedOut) => {
                tracing::warn!(%failure, "keeping the streets for offline use");
                Some(End::Unreached)
            }
            (Request::Metadata, _) => {
                tracing::warn!(%failure, "keeping the streets for offline use");
                Some(End::Refused(Site::Streets))
            }
            (Request::Tile, Why::Status(code)) if REFUSING.contains(&code) => {
                tracing::warn!(%failure, "keeping the streets for offline use");
                Some(End::Refused(Site::Streets))
            }
            (Request::Tile, _) => {
                self.report.skipped += 1;
                self.failed_in_a_row += 1;
                if self.failed_in_a_row >= FAILED_IN_A_ROW {
                    tracing::warn!(%failure, "keeping the streets for offline use");
                    return Some(End::Refused(Site::Streets));
                }
                tracing::debug!(%failure, "a street tile kept for offline use was skipped");
                None
            }
        }
    }
}

/// How a kept tile's save went.
enum Save {
    /// Written, this many bytes.
    Written(u64),
    /// Larger than the room left under the cap: nothing written.
    Full,
    /// The streets turned off: nothing written.
    Dropped,
    Failed,
}

/// Save `bytes`, `tile` as fetched, gzipped in the keep's directory `next` as of `now`, through
/// `guard` on the streets' directory `root`, when it fits in `room` bytes. Not synced
/// (`crate::streets::kept`). A failure is logged by its kind.
fn save(
    root: &Path,
    (next, room): (&Path, u64),
    guard: &Guard,
    tile: TileId,
    bytes: &[u8],
    now: SystemTime,
) -> Save {
    // An empty tile, a 204, is kept as a gzip stream of nothing, never as an empty file.
    let gzipped = if mvt::is_gzip(bytes) { Ok(bytes.to_vec()) } else { cache::gzip(bytes) };
    let gzipped = match gzipped {
        Ok(gzipped) => gzipped,
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "keeping a street tile for offline use");
            return Save::Failed;
        }
    };
    if gzipped.len() as u64 > room {
        return Save::Full;
    }
    let mut saved = Ok(());
    if !guard.write(root, || saved = cache::save_unsynced(next, tile, &gzipped, now)) {
        return Save::Dropped;
    }
    match saved {
        Ok(()) => Save::Written(gzipped.len() as u64),
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "keeping a street tile for offline use");
            Save::Failed
        }
    }
}

/// What a keep's territories ask: the circle, and the client with the key, made by the loop. No
/// `Debug`: it holds the center.
pub struct TerritoryOrder {
    /// The circle's center.
    pub center: World,
    /// The circle's radius, in meters.
    pub meters: f64,
}

/// A keep under way, as the loop holds it. No `Debug`: it holds the center.
pub struct Run {
    cancel: Arc<AtomicBool>,
    part: Part,
    territories: Option<TerritoryOrder>,
    streets: Option<StreetsPlan>,
    /// The territories' part ran.
    kept_territories: bool,
    /// The territories' requests planned and committed.
    requests: Option<u32>,
    committed: u32,
    /// The street tiles to fetch and fetched: all planned until the job says how many it fetches.
    tiles_of: u32,
    tiles_on: u32,
    /// The streets' job was started.
    streets_started: bool,
    /// The streets' part's report, once it is in.
    streets_report: Option<StreetsReport>,
}

/// What the loop starts next for a keep.
pub enum Next {
    /// Nothing yet.
    Wait,
    /// The territories' job, with this ask.
    Territories(KeepAsk),
    /// The streets' job, with this plan, through a guard the loop takes from the streets.
    Streets(StreetsPlan, Arc<AtomicBool>),
    /// The keep is over.
    Ended(End),
}

impl Run {
    /// A keep of `territories`, when they are kept, then `streets`, when they are. `None` with
    /// neither.
    #[must_use]
    pub fn start(
        territories: Option<TerritoryOrder>,
        streets: Option<StreetsPlan>,
    ) -> Option<Self> {
        if territories.is_none() && streets.is_none() {
            return None;
        }
        let tiles_of =
            streets.as_ref().map_or(0, |plan| u32::try_from(plan.tiles.len()).unwrap_or(u32::MAX));
        let part = if territories.is_some() { Part::Starting } else { Part::Streets };
        Some(Self {
            cancel: Arc::new(AtomicBool::new(false)),
            part,
            territories,
            streets,
            kept_territories: false,
            requests: None,
            committed: 0,
            tiles_of,
            tiles_on: 0,
            streets_started: false,
            streets_report: None,
        })
    }

    /// Whether it keeps territories: the map's own territory fetch waits while it does.
    #[must_use]
    pub const fn has_territories(&self) -> bool {
        self.territories.is_some()
    }

    /// Whether it keeps streets: turning the streets off cancels it.
    #[must_use]
    pub const fn has_streets(&self) -> bool {
        self.streets.is_some()
    }

    /// What to start now, with the map's own territory fetch `busy` or not. A keep's territories
    /// start once it is not, and its streets once the territories are kept, or at once without
    /// them. A keep canceled before its next job starts ends here.
    pub fn next(&mut self, busy: bool) -> Next {
        let canceled = self.cancel.load(Ordering::Relaxed);
        match self.part {
            Part::Starting if canceled => Next::Ended(End::Canceled),
            Part::Starting if busy => Next::Wait,
            Part::Starting => {
                let Some(order) = &self.territories else { return Next::Wait };
                self.part = Part::Territories;
                let at = order.center.point();
                let cancel = Arc::clone(&self.cancel);
                Next::Territories(KeepAsk::new(at.lat, at.lon, order.meters, cancel))
            }
            Part::Streets if !self.streets_started => {
                self.streets_started = true;
                match self.streets.clone() {
                    _ if canceled => Next::Ended(End::Canceled),
                    Some(plan) => Next::Streets(plan, Arc::clone(&self.cancel)),
                    None => Next::Ended(End::Kept { tiles: None, territories: true }),
                }
            }
            Part::Territories | Part::Streets => Next::Wait,
        }
    }

    /// The territories' job planned `of` requests.
    pub const fn planned(&mut self, of: u32) {
        self.requests = Some(of);
    }

    /// The territories' job committed a request.
    pub const fn committed(&mut self) {
        self.committed += 1;
    }

    /// The streets' job has done `on` of the `of` tiles it fetches.
    pub const fn tiles(&mut self, on: u32, of: u32) {
        self.tiles_on = on;
        self.tiles_of = of;
    }

    /// The territories' job reported `report`: how the keep ended when they were not kept. When
    /// they were, the streets come next ([`Self::next`]), or the keep ends there without them.
    pub fn territories_done(&mut self, report: &KeepReport) -> Option<End> {
        if let Some(end) = territory_end(&report.outcome) {
            return Some(end);
        }
        self.kept_territories = true;
        self.part = Part::Streets;
        None
    }

    /// The streets' job reported `report`: the keep is over.
    pub fn streets_done(&mut self, report: StreetsReport) -> End {
        self.streets_report = Some(report);
        match report.end {
            End::Kept { tiles, .. } => End::Kept { tiles, territories: self.kept_territories },
            other => other,
        }
    }

    /// The operator canceled it: each job stops at its next check, and one waiting to start ends
    /// at the loop's next [`Self::next`].
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// How far it has come.
    #[must_use]
    pub fn progress(&self) -> Progress {
        match self.part {
            Part::Starting => Progress { part: Part::Starting, on: 0, of: 0 },
            Part::Territories => Progress {
                part: Part::Territories,
                on: self.committed,
                of: self.requests.unwrap_or(0),
            },
            Part::Streets => Progress { part: Part::Streets, on: self.tiles_on, of: self.tiles_of },
        }
    }

    /// The streets' tiles planned, the territories' requests made, and what the streets took, for
    /// the ended line.
    #[must_use]
    pub fn counts(&self) -> Counts {
        let report = self.streets_report;
        Counts {
            tiles_of: self
                .streets
                .as_ref()
                .map_or(0, |plan| u32::try_from(plan.tiles.len()).unwrap_or(u32::MAX)),
            kept: report.map_or(0, |report| report.kept),
            reused: report.map_or(0, |report| report.reused),
            skipped: report.map_or(0, |report| report.skipped),
            bytes: report.map_or(0, |report| report.bytes),
            requests: self.committed,
        }
    }
}

/// What a keep took, for its ended line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// The street tiles planned.
    pub tiles_of: u32,
    /// The street tiles kept, those reused among them.
    pub kept: u32,
    /// The street tiles reused from a fresh copy, with no request.
    pub reused: u32,
    /// The street tiles skipped.
    pub skipped: u32,
    /// The bytes the kept street tiles came to, as [`StreetsReport::bytes`].
    pub bytes: u64,
    /// The territories' requests committed.
    pub requests: u32,
}

/// A keep's started line, for the log: `keep for offline started: streets zoom 9-14, 2480 tiles,
/// 12 to fetch, area 3 of 5, adds, territories 12 requests`, with `fetch` the tiles to fetch when
/// the page read them, and `placed` what the keep does to the `kept` areas kept now. Counts and the
/// kind alone.
#[must_use]
pub fn started_line(
    streets: Option<&StreetsPlan>,
    (fetch, placed): (Option<u32>, (Placement, usize)),
    requests: Option<Option<u32>>,
) -> String {
    let streets = streets.map_or_else(
        || "streets off".to_owned(),
        |plan| {
            let (low, top) = (*ZOOMS.start() + 1, plan.top + 1);
            let fetch = fetch.map_or_else(String::new, |fetch| format!(", {fetch} to fetch"));
            let area = match placed {
                (Placement::Add, kept) => format!("area {} of {KEPT_AREAS}, adds", kept + 1),
                (Placement::Replace { why: wartui_app::openfreemap::Why::Near, .. }, _) => {
                    "replaces the nearby area".to_owned()
                }
                (Placement::Replace { .. }, _) => "replaces the oldest".to_owned(),
            };
            format!("streets zoom {low}-{top}, {} tiles{fetch}, {area}", plan.tiles.len())
        },
    );
    let territories = match requests {
        None => "territories off".to_owned(),
        Some(None) => "territories, requests unknown".to_owned(),
        Some(Some(of)) => format!("territories {of} requests"),
    };
    format!("keep for offline started: {streets}, {territories}")
}

/// A keep's ended line, for the log: how it ended and what it took. Counts alone.
#[must_use]
pub fn ended_line(end: End, counts: Counts) -> String {
    let how = match end {
        End::Kept { .. } => "kept",
        End::Capped { .. } => "stopped at the byte cap",
        End::NoRoom => "not enough space",
        End::Unreached => "no host reached",
        End::KeyRefused => "WDGWars refused the key",
        End::Refused(Site::Territories) => "WDGWars answered otherwise",
        End::Refused(Site::Streets) => "the tile host answered otherwise",
        End::Unsaved => "not saved",
        End::Stopped => "a job's thread ended",
        End::Canceled => "canceled",
    };
    let Counts { tiles_of, kept, reused, skipped, bytes, requests } = counts;
    let fetched = kept - reused;
    format!(
        "keep for offline ended: {how}; streets {kept} of {tiles_of} tiles kept, {reused} reused, \
         {fetched} fetched, {skipped} skipped, {bytes} bytes; territories {requests} requests"
    )
}
