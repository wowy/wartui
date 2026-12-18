//! One step of a map view's fetch, as every front end's job runs it: read the view's stored tiles,
//! plan the next region, and fetch it into the file. Blocking, and pure of any front end: the
//! phone's job and the Pager's both run it, and each words and logs what it returns.
//!
//! A step fetches at most one region. The caller plans again after a commit, so a view larger
//! than one region, or across the antimeridian, takes several steps, as [`super::next_request`]
//! says. The view's own tiles are the trim's `keep`, so a step never evicts the view it fills.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use wartui_core::territory::{Bounds, Reader, Region, Territories, TerritoryError, Tile};

use super::{Client, FetchError, Fetched, next_request};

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
