//! Which region a map view asks for next: pure, so a caller decides when to ask and a test
//! decides the clock.
//!
//! A plan covers the due tiles of one covering region at a time, the one holding the view's west
//! edge first. When they fit in [`MAX_SIDE`] a side, one request takes them all. When they do not,
//! the request is a window centered on the due tile nearest the view's middle, where the operator
//! is looking, and the next plan takes what is left.

use std::collections::HashMap;
use std::time::Duration;

use wartui_core::territory::{Bounds, Region, Tile};

use super::{MAX_SIDE, MIN_ZOOM};

/// Whether a tile is due. `fetched_at` is `None` for a tile never fetched, which is always due.
/// With `age` `None`, the operator's "never", a stored tile is never due. Otherwise a stored tile
/// is due once `age` has passed since `fetched_at`, or when it is stamped later than `now`, so a
/// clock that moved back heals at the next fetch.
#[must_use]
pub fn due(now: i64, fetched_at: Option<i64>, age: Option<Duration>) -> bool {
    let Some(fetched_at) = fetched_at else {
        return true;
    };
    let Some(age) = age else {
        return false;
    };
    if fetched_at > now {
        return true;
    }
    let age = i64::try_from(age.as_secs()).unwrap_or(i64::MAX);
    now.saturating_sub(fetched_at) >= age
}

/// The region to ask for next for `view` at `zoom`, or `None` when nothing is due or the zoom is
/// below [`MIN_ZOOM`]. `stored` is what [`wartui_core::territory::Reader::tiles_in`] reads for
/// `view`: a tile absent from it was never fetched. The answer holds at least one due tile and is
/// at most [`MAX_SIDE`] a side.
#[must_use]
pub fn next_request(
    view: Bounds,
    zoom: f64,
    stored: &[Tile],
    now: i64,
    age: Option<Duration>,
) -> Option<Region> {
    if !zoom.is_finite() || zoom < MIN_ZOOM {
        return None;
    }
    let fetched: HashMap<(i16, i16), i64> =
        stored.iter().map(|tile| ((tile.lat, tile.lng), tile.fetched_at)).collect();
    Region::covering(view).into_iter().find_map(|covering| {
        let due_tiles: Vec<(i16, i16)> = (covering.south()..covering.north())
            .flat_map(|lat| (covering.west()..covering.east()).map(move |lng| (lat, lng)))
            .filter(|tile| due(now, fetched.get(tile).copied(), age))
            .collect();
        window(covering, &due_tiles)
    })
}

/// The request for `due_tiles` of `covering`: their bounding rectangle, or a [`MAX_SIDE`] window
/// of it around the due tile nearest `covering`'s middle. `None` when none is due.
fn window(covering: Region, due_tiles: &[(i16, i16)]) -> Option<Region> {
    let &first = due_tiles.first()?;
    let (mut south, mut west, mut north, mut east) = (first.0, first.1, first.0, first.1);
    for &(lat, lng) in due_tiles {
        south = south.min(lat);
        north = north.max(lat);
        west = west.min(lng);
        east = east.max(lng);
    }
    // Half-open.
    let (north, east) = (north + 1, east + 1);

    // Doubled, so a tile's middle and the region's are whole numbers.
    let middle = (
        i32::from(covering.south()) + i32::from(covering.north()),
        i32::from(covering.west()) + i32::from(covering.east()),
    );
    let distance = |&(lat, lng): &(i16, i16)| {
        let dlat = 2 * i32::from(lat) + 1 - middle.0;
        let dlng = 2 * i32::from(lng) + 1 - middle.1;
        dlat * dlat + dlng * dlng
    };
    // The first of equals, south-west first.
    let anchor = due_tiles.iter().min_by_key(|tile| distance(tile)).copied().unwrap_or(first);

    let (south, north) = span(south, north, anchor.0);
    let (west, east) = span(west, east, anchor.1);
    Region::new(south, west, north, east)
}

/// `from..to`, or a [`MAX_SIDE`] window of it centered on `anchor` and moved to stay inside.
fn span(from: i16, to: i16, anchor: i16) -> (i16, i16) {
    if to - from <= MAX_SIDE {
        return (from, to);
    }
    let start = (anchor - MAX_SIDE / 2).clamp(from, to - MAX_SIDE);
    (start, start + MAX_SIDE)
}
