//! OpenFreeMap, where every front end's street tiles come from: the limits its terms set on an
//! offline download, and the box and tile count of one, shared by the phone's plan and the
//! Pager's.
//!
//! **OpenFreeMap's terms set the limits.** openfreemap.org/tos, "Last Updated: November 24, 2026",
//! forbids collecting "data from the service in automated ways, except for offline downloads as
//! described below": "Your app may let users download areas for offline use if each download is:
//! at most 3,000 tiles and at most 50 MB, made with at most 4 parallel requests, sent with a unique
//! User-Agent identifying your app." And: "Larger areas or long routes can be saved as several
//! separate downloads, each started by the user and each within these limits." So:
//!
//! - One press is one download. No front end starts one by itself or retries one.
//! - A plan holds at most [`TILE_CAP`] tiles ([`top_zoom`]). A download stops at [`BYTE_CAP`] and
//!   makes at most [`PARALLEL`] requests at once. Every request sends the app's own User-Agent
//!   ([`crate::agent`]).
//!
//! **A plan is the circle's bounding box** ([`TileBox`]), clamped to Web Mercator's latitudes. It
//! never wraps the antimeridian: the phone's MapLibre region is a box that cannot cross it, so a
//! box that reaches it keeps only the center's side, and the Pager plans the same box. The count
//! is the slippy-map count at each zoom, which holds for OpenFreeMap's 512-pixel tiles too.
//!
//! **A device keeps up to [`KEPT_AREAS`] areas, each from one download.** The terms cap each
//! download and set no limit on what a device keeps, and they name several separate downloads as
//! the way to save a larger area or a long route. So each kept area is one keep the operator
//! started, within the limits, and no front end chains keeps or starts one by itself. Five areas
//! hold at most 250 MB: beside the Pager's 200 MB of saved streets, well clear of the 256 MiB a
//! capture keeps free (`wartui_core::space::RESERVE`).
//!
//! **A keep replaces an area when its center lies within a quarter of that area's radius**
//! ([`place`]), whatever the new radius, and adds one otherwise. A keep repeated at the same spot,
//! to refresh it or at another radius, then replaces it, and a route of keeps that overlap, each a
//! radius or so apart, adds an area for each. With [`KEPT_AREAS`] kept and none near, the keep
//! replaces the oldest. Both front ends replace only once the keep ends kept or stopped at the
//! byte cap, so a keep that fails costs nothing kept.
//!
//! **A box's edges say where the operator is**, so [`TileBox`]'s `Debug` prints none of them, and
//! neither does [`KeptCenter`]'s.

use std::f64::consts::PI;
use std::fmt;
use std::ops::RangeInclusive;

/// The most tiles one download takes, by OpenFreeMap's terms.
pub const TILE_CAP: u32 = 3_000;

/// The most bytes one download takes, by OpenFreeMap's terms: 50 MB, in decimal megabytes.
pub const BYTE_CAP: u64 = 50_000_000;

/// The most requests one download makes at once, by OpenFreeMap's terms.
pub const PARALLEL: u32 = 4;

/// The highest zoom OpenFreeMap serves: its TileJSON's `maxzoom`.
pub const TOP_ZOOM: u8 = 14;

/// The most areas a device keeps for offline use, each from one download.
pub const KEPT_AREAS: usize = 5;

/// The Earth's mean radius, in meters.
pub const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// The northmost and southmost latitude Web Mercator draws, in degrees.
pub const MERCATOR_LAT: f64 = 85.051_128_78;

/// Meters in a degree of latitude, and of longitude at the equator.
const M_PER_DEGREE: f64 = 111_320.0;

/// The box around a circle a download keeps, in degrees. Its `Debug` prints none of its edges.
#[derive(Clone, Copy, PartialEq)]
pub struct TileBox {
    /// The south edge.
    pub south: f64,
    /// The west edge, never east of `east`.
    pub west: f64,
    /// The north edge.
    pub north: f64,
    /// The east edge.
    pub east: f64,
}

impl fmt::Debug for TileBox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TileBox").finish_non_exhaustive()
    }
}

impl TileBox {
    /// The box around the circle of `meters` around `lat`, `lon` in degrees, clamped to Web
    /// Mercator's latitudes and never wrapping the antimeridian. `None` for a center that is not
    /// finite or lies off the globe, or a radius that is not finite and positive.
    #[must_use]
    pub fn around(lat: f64, lon: f64, meters: f64) -> Option<Self> {
        if !lat.is_finite() || !lon.is_finite() || lat.abs() > 90.0 || lon.abs() > 180.0 {
            return None;
        }
        if !meters.is_finite() || meters <= 0.0 {
            return None;
        }
        let dlat = meters / M_PER_DEGREE;
        let dlon = meters / (M_PER_DEGREE * lat.to_radians().cos());
        let south = (lat - dlat).clamp(-MERCATOR_LAT, MERCATOR_LAT);
        let north = (lat + dlat).clamp(-MERCATOR_LAT, MERCATOR_LAT);
        // Clamped, never wrapped: a box that reaches the antimeridian keeps the center's side.
        let west = (lon - dlon).max(-180.0);
        let east = (lon + dlon).min(180.0);
        Some(Self { south, west, north, east })
    }

    /// The columns at `zoom` that meet the box, west to east.
    #[must_use]
    pub fn columns(&self, zoom: u8) -> RangeInclusive<u32> {
        let n = 1_u32 << zoom;
        column(self.west, n)..=column(self.east, n)
    }

    /// The rows at `zoom` that meet the box, north to south.
    #[must_use]
    pub fn rows(&self, zoom: u8) -> RangeInclusive<u32> {
        let n = 1_u32 << zoom;
        row(self.north, n)..=row(self.south, n)
    }

    /// The tiles at `zoom` that meet the box, by the slippy-map scheme.
    #[must_use]
    pub fn tiles_at(&self, zoom: u8) -> u64 {
        let (columns, rows) = (self.columns(zoom), self.rows(zoom));
        u64::from(columns.end() - columns.start() + 1) * u64::from(rows.end() - rows.start() + 1)
    }
}

/// The highest zoom of `zooms` whose tiles in `area`, every zoom from the range's start to it
/// together, stay within `cap`, and that total. A wider box keeps less detail. `None` when the
/// range's first zoom alone passes the cap, or the range is empty.
#[must_use]
pub fn top_zoom(area: &TileBox, zooms: RangeInclusive<u8>, cap: u32) -> Option<(u8, u32)> {
    let mut total = 0;
    let mut kept = None;
    for zoom in zooms {
        total += area.tiles_at(zoom);
        if total > u64::from(cap) {
            break;
        }
        kept = Some((zoom, u32::try_from(total).unwrap_or(cap)));
    }
    kept
}

/// One kept area, as [`place`] reads it: its id, its center and radius, and when it was kept. Its
/// `Debug` prints no coordinate.
#[derive(Clone, Copy, PartialEq)]
pub struct KeptCenter {
    /// The front end's own name for the area.
    pub id: u64,
    /// The center's latitude, in degrees.
    pub lat: f64,
    /// The center's longitude, in degrees.
    pub lon: f64,
    /// The radius kept, in meters.
    pub meters: f64,
    /// When it was kept, in Unix seconds.
    pub kept_unix: i64,
}

impl fmt::Debug for KeptCenter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeptCenter")
            .field("id", &self.id)
            .field("meters", &self.meters)
            .field("kept_unix", &self.kept_unix)
            .finish_non_exhaustive()
    }
}

/// What a keep does to the areas kept, once it ends kept or stopped at the byte cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// It adds an area.
    Add,
    /// It replaces the area `id`.
    Replace {
        /// The area replaced.
        id: u64,
        /// Why that one.
        why: Why,
    },
}

/// Why a keep replaces an area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Its center lies within a quarter of the area's radius.
    Near,
    /// [`KEPT_AREAS`] are kept and none is near: the oldest goes.
    Oldest,
}

/// What a keep around `lat`, `lon` does to `areas` (the module's `//!`): it replaces the nearest
/// area whose center lies within a quarter of that area's radius, else adds one while fewer than
/// [`KEPT_AREAS`] are kept, else replaces the oldest by its keep time, the lowest id on a tie.
#[must_use]
pub fn place(areas: &[KeptCenter], lat: f64, lon: f64) -> Placement {
    let near = areas
        .iter()
        .map(|area| (area, distance_m(lat, lon, area.lat, area.lon)))
        .filter(|(area, far)| *far <= area.meters / 4.0)
        .min_by(|(a, far_a), (b, far_b)| far_a.total_cmp(far_b).then(a.id.cmp(&b.id)));
    if let Some((area, _)) = near {
        return Placement::Replace { id: area.id, why: Why::Near };
    }
    if areas.len() < KEPT_AREAS {
        return Placement::Add;
    }
    match areas.iter().min_by_key(|area| (area.kept_unix, area.id)) {
        Some(oldest) => Placement::Replace { id: oldest.id, why: Why::Oldest },
        None => Placement::Add,
    }
}

/// The great-circle distance, in meters, between two points in degrees.
#[must_use]
pub fn distance_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (phi1, phi2) = (lat1.to_radians(), lat2.to_radians());
    let half_dphi = (phi2 - phi1) / 2.0;
    let half_dlambda = (lon2 - lon1).to_radians() / 2.0;
    let a = half_dphi.sin().powi(2) + phi1.cos() * phi2.cos() * half_dlambda.sin().powi(2);
    2.0 * EARTH_RADIUS_M * a.sqrt().min(1.0).asin()
}

/// The column holding `lon`, of `n`.
fn column(lon: f64, n: u32) -> u32 {
    index((lon + 180.0) / 360.0, n)
}

/// The row holding `lat`, of `n`, counted from the north.
fn row(lat: f64, n: u32) -> u32 {
    let lat = lat.to_radians();
    index((1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / PI) / 2.0, n)
}

/// The tile of `n` holding `fraction` of the way across, clamped to the first and the last.
fn index(fraction: f64, n: u32) -> u32 {
    // Clamped into 0..n, which a u32 holds exactly.
    (fraction * f64::from(n)).floor().clamp(0.0, f64::from(n - 1)) as u32
}
