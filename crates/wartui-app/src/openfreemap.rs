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
//! **A box's edges say where the operator is**, so [`TileBox`]'s `Debug` prints none of them.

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
