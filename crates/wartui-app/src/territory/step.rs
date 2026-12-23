//! One step of a map view's fetch, as every front end's job runs it: read the view's stored tiles,
//! plan the next region, and fetch it into the file. Blocking, and pure of any front end: the
//! phone's job and the Pager's both run it, and each words and logs what it returns.
//!
//! A step fetches at most one region. The caller plans again after a commit, so a view larger
//! than one region, or across the antimeridian, takes several steps, as [`super::next_request`]
//! says. The view's own tiles are the trim's `keep`, so a step never evicts the view it fills.
//!
//! **SAVE FOR OFFLINE is one job for the whole circle** ([`keep`]), the phone's and the Pager's
//! alike: it plans once ([`KeepPlan`]) and fetches each due region in turn, nearest first, saying
//! how many it plans and when each commits. Each fetch passes the whole circle to the trim as
//! `keep`, so a later region never evicts an earlier one. A failure or a cancel ends it, and what
//! landed stays. Each front end decides when a keep may run beside its view's own fetch, and words
//! how it ended.
//!
//! **A keep's center never reaches a log.** It says where the operator is, so a [`KeepAsk`] has no
//! `Debug`, and the job logs counts, bytes and durations alone.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use wartui_core::territory::{Bounds, Reader, Region, Territories, TerritoryError, Tile};

use super::{Client, FetchError, Fetched, KeepPlan, next_request};

/// What a step did.
pub enum Step {
    /// Nothing in view was due. `stored` is the view's stored tiles, as the plan read them.
    NothingDue {
        /// The stored tiles that meet the view.
        stored: Vec<Tile>,
    },
    /// A region was fetched and committed.
    Fetched(Fetched),
}

/// Plan the next region for `view` at `zoom` against the territories at `path`, and fetch it
/// through `client`, stamping it `now` (Unix seconds). A stored tile older than `age` is due.
/// `fetching` runs with the region once it is planned, before it is asked for. A missing file
/// holds no tile; the fetch creates it and its directory.
///
/// # Errors
/// As [`Client::fetch`], and [`FetchError::Store`] when the file cannot be opened for writing.
#[allow(clippy::too_many_arguments)]
pub fn fetch_next(
    path: &Path,
    client: &Client,
    view: Bounds,
    zoom: f64,
    age: Duration,
    now: i64,
    cancel: &AtomicBool,
    fetching: impl FnOnce(Region),
) -> Result<Step, FetchError> {
    let stored = stored_in(path, view);
    let Some(region) = next_request(view, zoom, &stored, now, age) else {
        return Ok(Step::NothingDue { stored });
    };
    fetching(region);
    let mut territories = open_writer(path)?;
    let fetched = client.fetch(region, &Region::covering(view), &mut territories, now, cancel)?;
    Ok(Step::Fetched(fetched))
}

/// The writer on the territories at `path`, created with its directory when missing.
///
/// # Errors
/// [`FetchError::Store`] when the directory cannot be created or the file opened.
pub fn open_writer(path: &Path) -> Result<Territories, FetchError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(TerritoryError::Io)?;
    }
    Ok(Territories::open(path)?)
}

/// The stored tiles that meet `view`: none when the file is missing or cannot be read, which is
/// logged without the view, and which the next fetch rebuilds.
#[must_use]
pub fn stored_in(path: &Path, view: Bounds) -> Vec<Tile> {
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

/// What a keep is asked to do: fetch the due tiles of a circle. No `Debug`: it holds the center.
pub struct KeepAsk {
    lat: f64,
    lon: f64,
    meters: f64,
    cancel: Arc<AtomicBool>,
}

impl KeepAsk {
    /// A keep of the circle of `meters` around `lat`, `lon` in degrees, which reads `cancel` before
    /// each request and as each answer arrives.
    #[must_use]
    pub const fn new(lat: f64, lon: f64, meters: f64, cancel: Arc<AtomicBool>) -> Self {
        Self { lat, lon, meters, cancel }
    }

    /// The circle's center, `(lat, lon)` in degrees.
    #[must_use]
    pub const fn center(&self) -> (f64, f64) {
        (self.lat, self.lon)
    }

    /// The circle's radius, in meters.
    #[must_use]
    pub const fn meters(&self) -> f64 {
        self.meters
    }
}

/// How a keep ended.
pub enum KeepOutcome {
    /// Every due region was fetched and committed; the circle's tiles hold `cells`.
    Kept {
        /// The cells the circle's stored tiles hold.
        cells: u32,
    },
    /// It was canceled. What landed before stays.
    Canceled,
    /// A fetch stored nothing, and the keep ended there. What landed before stays.
    Failed(FetchError),
    /// The job panicked before it reported.
    Stopped,
}

/// A keep's report.
pub struct KeepReport {
    /// How it ended.
    pub outcome: KeepOutcome,
    /// What the file holds as the keep ended, `None` when it could not be read.
    pub stored: Option<Stored>,
}

/// What the whole file holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stored {
    /// The cells its tiles hold.
    pub cells: u32,
    /// When its oldest tile was fetched, in Unix seconds; `None` with no tile.
    pub oldest: Option<i64>,
}

/// The keep's job: plan `ask`'s circle against the territories at `path`, and fetch its due
/// regions through `client` in turn, nearest first, each stamped `clock()` (Unix seconds) and
/// passing the whole circle as the trim's `keep`. Blocking. `planned` runs once with the count of
/// requests, and `committed` after each region commits. It stops at the first failure or cancel,
/// and what landed before stays.
pub fn keep(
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
        // The front end checked the center before it asked.
        planned(0);
        return KeepReport { outcome: KeepOutcome::Kept { cells: 0 }, stored: read_stored(path) };
    };
    let requests = plan.requests(&stored_for(path, plan.keep()), clock());
    planned(u32::try_from(requests.len()).unwrap_or(u32::MAX));
    let tiles: u32 = requests.iter().map(|region| region.tiles()).sum();
    tracing::debug!(regions = requests.len(), tiles, "keeping WDGWars territories for offline use");
    let mut failed = None;
    if !requests.is_empty() {
        match open_writer(path) {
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

/// The circle of `meters` around `lat`, `lon` in degrees: how many requests a keep there makes
/// against the territories at `path` as of `now` (Unix seconds). Blocking. `None` for a circle
/// that cannot be planned.
#[must_use]
pub fn keep_requests(path: &Path, lat: f64, lon: f64, meters: f64, now: i64) -> Option<u32> {
    let plan = KeepPlan::new(lat, lon, meters)?;
    let requests = plan.requests(&stored_for(path, plan.keep()), now);
    Some(u32::try_from(requests.len()).unwrap_or(u32::MAX))
}

/// `duration` in milliseconds, to a tenth, as a timing log gives it.
#[must_use]
pub fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 10_000.0).round() / 10.0
}

/// What the whole file at `path` holds: nothing when it is missing or no import has filled it,
/// `None` when it cannot be read, which is logged.
#[must_use]
pub fn read_stored(path: &Path) -> Option<Stored> {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use wartui_core::territory::Region;

    use super::{KeepAsk, KeepOutcome, Stored, keep_with};
    use crate::territory::{FetchError, Fetched, KeepPlan};

    /// A synthetic center, in the open Atlantic.
    const HERE: (f64, f64) = (0.5, -30.5);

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

    #[test]
    fn territory_keep_passes_whole_circle_to_trim_when_fetching_each_region() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("data").join("territories.db");
        let (lat, lon) = HERE;
        let meters = 400_000.0;
        let ask = KeepAsk::new(lat, lon, meters, Arc::new(AtomicBool::new(false)));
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
        let ask = KeepAsk::new(lat, lon, 400_000.0, Arc::new(AtomicBool::new(false)));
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
    fn territory_keep_requests_counts_due_regions_when_file_is_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("territories.db");
        let (lat, lon) = HERE;
        let plan = KeepPlan::new(lat, lon, 160_000.0).expect("a plan");
        let counted = super::keep_requests(&path, lat, lon, 160_000.0, 0);
        assert_eq!(counted, Some(u32::try_from(plan.requests(&[], 0).len()).unwrap()));
        assert_eq!(super::keep_requests(&path, f64::NAN, lon, 160_000.0, 0), None);
    }
}
