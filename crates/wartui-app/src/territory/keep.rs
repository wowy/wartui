//! Which regions KEEP FOR OFFLINE asks for: the 1° tiles that meet a circle around the phone,
//! less those fetched within one grid rebuild, packed into regions. Pure, so a test decides the
//! clock and the cache.
//!
//! A tile is in when the great-circle distance from the center to its nearest point is within the
//! radius, so the circle is the same on the ground at any latitude: near a pole it takes more
//! columns than at the equator, and a circle that holds a pole takes every column of its rows.
//!
//! A request holds only due tiles. A tile fetched within [`GRID_REBUILD`] has nothing newer on
//! the site, so a fresh tile between two due ones is never asked for again: the due tiles are
//! packed into strict rectangles of at most [`MAX_SIDE`] a side, never a bounding box. Packing is
//! greedy and deterministic, south-west corner first, and a rectangle never crosses the
//! antimeridian, which a [`Region`] cannot.
//!
//! The requests go nearest the center first, so a cancel or a failure leaves the nearest regions
//! stored. [`KeepPlan::keep`] packs every tile of the circle the same way: each fetch passes it as
//! the trim's `keep`, so a later request never evicts what an earlier one stored.
//!
//! A circle that holds a pole is bounded only by its rows: the largest radius at a pole is about 4
//! rows of 360 tiles, about 45 regions of nearly empty data. That is accepted, as rare and cheap.
//!
//! The center says where the operator is, so a plan has no `Debug`.

use std::collections::{HashMap, HashSet};

use wartui_core::territory::{Region, Tile};

use super::{GRID_REBUILD, MAX_SIDE, due};

/// The Earth's mean radius, in meters.
pub const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// The 1° tiles a circle meets, and the regions that hold them. No `Debug`: it holds the center.
pub struct KeepPlan {
    /// The center's latitude, in degrees.
    lat: f64,
    /// The center's longitude, in degrees, in `[−180°, 180°)`.
    lon: f64,
    /// Every tile meeting the circle, by its south and west edges, south to north, then west to
    /// east.
    tiles: Vec<(i16, i16)>,
    /// `tiles`, packed.
    keep: Vec<Region>,
}

impl KeepPlan {
    /// The plan for the circle of `radius_m` meters around `lat`, `lon` in degrees. `None` for a
    /// center that is not finite or lies past a pole, or a radius that is not finite and positive.
    #[must_use]
    pub fn new(lat: f64, lon: f64, radius_m: f64) -> Option<Self> {
        if !lat.is_finite() || !lon.is_finite() || lat.abs() > 90.0 {
            return None;
        }
        if !radius_m.is_finite() || radius_m <= 0.0 {
            return None;
        }
        let lon = wrap_degrees(lon);
        let tiles = circle_tiles(lat, lon, radius_m);
        let keep = pack(&tiles);
        Some(Self { lat, lon, tiles, keep })
    }

    /// Every tile meeting the circle, packed: the `keep` every fetch passes to the trim.
    #[must_use]
    pub fn keep(&self) -> &[Region] {
        &self.keep
    }

    /// The circle's tiles that are due at `now` (Unix seconds), by [`due`] with an age of
    /// [`GRID_REBUILD`], packed, nearest the center first. `stored` is what the cache holds; a tile
    /// absent from it was never fetched, and a tile in it outside the circle is ignored.
    #[must_use]
    pub fn requests(&self, stored: &[Tile], now: i64) -> Vec<Region> {
        let fetched: HashMap<(i16, i16), i64> =
            stored.iter().map(|tile| ((tile.lat, tile.lng), tile.fetched_at)).collect();
        let due_tiles: Vec<(i16, i16)> = self
            .tiles
            .iter()
            .copied()
            .filter(|tile| due(now, fetched.get(tile).copied(), Some(GRID_REBUILD)))
            .collect();
        let mut requests = pack(&due_tiles);
        let distance = |region: &Region| {
            let (south, north) = (f64::from(region.south()), f64::from(region.north()));
            let (west, east) = (f64::from(region.west()), f64::from(region.east()));
            nearest_m(self.lat, self.lon, south, west, north, east)
        };
        requests.sort_by(|a, b| {
            distance(a)
                .total_cmp(&distance(b))
                .then(a.south().cmp(&b.south()))
                .then(a.west().cmp(&b.west()))
        });
        requests
    }

    /// The cells the circle's stored tiles hold. A tile in `stored` outside the circle is ignored,
    /// and a tile listed twice counts once.
    #[must_use]
    pub fn cells(&self, stored: &[Tile]) -> u32 {
        let cells: HashMap<(i16, i16), u32> =
            stored.iter().map(|tile| ((tile.lat, tile.lng), tile.cells)).collect();
        self.tiles
            .iter()
            .filter_map(|tile| cells.get(tile))
            .fold(0u32, |sum, &cells| sum.saturating_add(cells))
    }
}

/// The tiles meeting the circle of `radius_m` around `lat`, `lon` (wrapped), south to north, then
/// west to east.
fn circle_tiles(lat: f64, lon: f64, radius_m: f64) -> Vec<(i16, i16)> {
    let angle = radius_m / EARTH_RADIUS_M;
    let reach = angle.to_degrees();
    let row = |degrees: f64| (degrees.floor() as i32).clamp(-90, 89);
    let rows = row(lat - reach)..=row(lat + reach);

    let columns: Vec<i32> = if lat.abs() + reach >= 90.0 {
        // The circle holds a pole: every longitude meets it.
        (-180..=179).collect()
    } else {
        let ratio = (angle.sin() / lat.to_radians().cos()).min(1.0);
        let half = ratio.asin().to_degrees();
        let (west, east) = ((lon - half).floor() as i32, (lon + half).floor() as i32);
        if east - west + 1 >= 360 {
            (-180..=179).collect()
        } else {
            let mut columns: Vec<i32> = (west..=east).map(wrap_column).collect();
            columns.sort_unstable();
            columns.dedup();
            columns
        }
    };

    let home = (row(lat), wrap_column(lon.floor() as i32));
    let mut tiles = Vec::new();
    for south in rows {
        for &west in &columns {
            let (s, w) = (f64::from(south), f64::from(west));
            let meets = nearest_m(lat, lon, s, w, s + 1.0, w + 1.0) <= radius_m;
            if meets || (south, west) == home {
                // Both within ±180 by construction.
                tiles.push((south as i16, west as i16));
            }
        }
    }
    tiles
}

/// `tiles`, which are sorted south to north then west to east, packed into rectangles of at most
/// [`MAX_SIDE`] a side that hold only `tiles` and never cross the antimeridian.
fn pack(tiles: &[(i16, i16)]) -> Vec<Region> {
    let wanted: HashSet<(i16, i16)> = tiles.iter().copied().collect();
    let mut covered = HashSet::new();
    let mut regions = Vec::new();
    let free = |tile: (i16, i16), covered: &HashSet<(i16, i16)>| {
        wanted.contains(&tile) && !covered.contains(&tile)
    };
    for &(south, west) in tiles {
        if covered.contains(&(south, west)) {
            continue;
        }
        let mut east = west + 1;
        while east - west < MAX_SIDE && east <= 179 && free((south, east), &covered) {
            east += 1;
        }
        let mut north = south + 1;
        while north - south < MAX_SIDE
            && north <= 89
            && (west..east).all(|lng| free((north, lng), &covered))
        {
            north += 1;
        }
        for lat in south..north {
            for lng in west..east {
                covered.insert((lat, lng));
            }
        }
        if let Some(region) = Region::new(south, west, north, east) {
            regions.push(region);
        }
    }
    regions
}

/// The great-circle distance, in meters, from `lat`, `lon` to the nearest point of the box from
/// `south` to `north` and `west` to `east`, in degrees. The box spans less than 180° of longitude
/// and does not cross the antimeridian.
fn nearest_m(lat: f64, lon: f64, south: f64, west: f64, north: f64, east: f64) -> f64 {
    if (west..=east).contains(&lon) {
        // On the center's meridian, at the nearest latitude.
        return haversine_m(lat, lon, lat.clamp(south, north), lon);
    }
    // Off the box's longitudes, the nearest point lies on an edge meridian. Along a meridian the
    // distance has one minimum on its great circle, so on a span it is at the clamped foot or an
    // end.
    [west, east]
        .into_iter()
        .map(|edge| {
            let delta = wrap_degrees(edge - lon);
            let mut nearest =
                haversine_m(lat, lon, south, edge).min(haversine_m(lat, lon, north, edge));
            if delta.abs() < 90.0 {
                let foot = (lat.to_radians().tan() / delta.to_radians().cos()).atan().to_degrees();
                nearest = nearest.min(haversine_m(lat, lon, foot.clamp(south, north), edge));
            }
            nearest
        })
        .fold(f64::INFINITY, f64::min)
}

/// The great-circle distance, in meters, between two points in degrees.
fn haversine_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (phi1, phi2) = (lat1.to_radians(), lat2.to_radians());
    let half_dphi = (phi2 - phi1) / 2.0;
    let half_dlambda = (lon2 - lon1).to_radians() / 2.0;
    let a = half_dphi.sin().powi(2) + phi1.cos() * phi2.cos() * half_dlambda.sin().powi(2);
    2.0 * EARTH_RADIUS_M * a.sqrt().min(1.0).asin()
}

/// `degrees` taken into `[−180°, 180°)`.
fn wrap_degrees(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// A tile column taken into `−180..=179`.
fn wrap_column(column: i32) -> i32 {
    (column + 180).rem_euclid(360) - 180
}
