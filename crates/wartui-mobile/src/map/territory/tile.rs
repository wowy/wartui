//! The overlay as the map asks for it: one web-mercator tile at a time, read from the territory
//! cache and encoded as a Mapbox Vector Tile ([`mvt`]).
//!
//! **Tiles, because a map parses only those it shows.** A pan asks for the few tiles that come into
//! view, and MapLibre drops the ones that leave it. It also takes a version 2 vector tile's
//! polygons as they are, without the union pass it runs on other sources.
//!
//! **[`read`] blocks and shares nothing between calls.** The map asks on its own worker threads,
//! several tiles at once, so each call opens its own read-only connection. A tile's cells and its
//! stored 1° tiles come from one transaction, so from one import.
//!
//! **A failed read is `None`, and nothing to draw is an empty tile.** The map keeps an empty tile
//! until the data moves. One that failed MapLibre does not ask for again while it stays in view, so
//! a front end reads it a second time before it answers the map with an error.
//!
//! **Tiles run from [`DRAW_ZOOM`] to [`TILE_MAX_ZOOM`]**, and the map overzooms the last ones past
//! it. A map draws a tile of zoom `z` until it reaches `z + 1`, so the cells are merged into row
//! runs only when that whole span is below [`MERGE_ZOOM`] ([`merged`]). The gray grid is in a tile
//! exactly when its cells are not merged: a grid over runs would draw cells the runs do not show.
//!
//! **Everything is clipped to the tile's box grown by a buffer** ([`BUFFER`]), so a cell or a line
//! on a tile's edge is in both tiles and its stroke is not cut there. The box is in the tile's own
//! unwrapped longitudes, past ±180° at the world's sides, and what the cache holds is moved a full
//! turn to meet it ([`TileBox::turn`]). So the tiles on each side of the antimeridian hold the
//! cells just across it, and a grid column on it is in both, each clipped by the map to its own
//! half.
//!
//! **An edge rounds alike in every tile that holds it.** It is rounded in the whole world's units,
//! and the tile's corner, a whole number of them, is taken off after. Two cells that share an edge
//! share its coordinate, in one tile or across two.
//!
//! **A tile's address and edges never reach a log.** They say where the operator looks. The log
//! carries the zoom, counts, bytes and durations, and [`TileBox`] has no `Debug`.

use std::f64::consts::PI;
use std::path::Path;
use std::time::Instant;

use wartui_app::territory::step::millis;
use wartui_core::territory::{Bounds, CellsIn, Reader, Tile, View, ViewIn};

use super::{DRAW_ZOOM, MERGE_ZOOM, TILE_MAX_ZOOM, degrees};

mod mvt;

pub use mvt::{CELLS_LAYER, COLOR_PROPERTY, GRID_LAYER};

/// How far past its edges a tile reaches, in [`mvt::EXTENT`]'s units. Wider than half of any stroke
/// the overlay draws.
const BUFFER: i32 = 64;

/// One degree in micro-degrees.
const DEGREE: i64 = 1_000_000;

/// A full turn of longitude in micro-degrees.
const TURN: i64 = 360 * DEGREE;

/// Whether a tile of zoom `z` holds row runs and no grid, rather than single cells and the grid:
/// whether every zoom the map draws it at, up to `z + 1`, is below [`MERGE_ZOOM`].
fn merged(z: u8) -> bool {
    f64::from(z) + 1.0 <= MERGE_ZOOM
}

/// The tile `z`/`x`/`y` of the territories at `path`, as a vector tile. Blocking. Empty for a zoom
/// outside the tile zooms, an address off the zoom's range, a missing file, or a tile with nothing
/// to draw. `None` when the read fails, which is logged without the tile.
pub(crate) fn read(path: &Path, z: u8, x: u32, y: u32) -> Option<Vec<u8>> {
    let Some(tile) = TileBox::new(z, x, y) else {
        return Some(Vec::new());
    };
    if !path.exists() {
        return Some(Vec::new());
    }
    let merge = merged(z);
    let began = Instant::now();
    let read = Reader::open(path).and_then(|reader| reader.view_in(tile.bounds, usize::MAX, merge));
    let ViewIn { cells, tiles } = match read {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(%error, "reading a WDGWars territory tile");
            return None;
        }
    };
    let view = match cells {
        CellsIn::View(view) => view,
        // No cell passes a cap of `usize::MAX`.
        CellsIn::NoData | CellsIn::OverCap => return Some(Vec::new()),
    };
    let read_ms = millis(began.elapsed());
    let built = Instant::now();
    let cells = tile.cells(&view);
    let lines = if merge { Vec::new() } else { tile.lines(&tiles, &view) };
    let bytes = mvt::encode(&cells, &lines);
    tracing::debug!(
        read_ms,
        encode_ms = millis(built.elapsed()),
        bytes = bytes.len(),
        runs = cells.len(),
        lines = lines.len(),
        z,
        merge,
        "built WDGWars territory tile"
    );
    Some(bytes)
}

/// A tile's address, with its buffered box in micro-degrees, its longitudes unwrapped.
struct TileBox {
    z: u8,
    x: u32,
    y: u32,
    west: i64,
    south: i64,
    east: i64,
    north: i64,
    /// The box, as the cache is read for it.
    bounds: Bounds,
}

impl TileBox {
    /// `None` for a zoom outside the tile zooms, or an address off the zoom's range.
    fn new(z: u8, x: u32, y: u32) -> Option<Self> {
        if f64::from(z) < DRAW_ZOOM || z > TILE_MAX_ZOOM || x.max(y) >= 1 << z {
            return None;
        }
        let across = f64::from(1_u32 << z);
        let buffer = f64::from(BUFFER) / f64::from(mvt::EXTENT);
        let lng = |x: f64| (x / across * 360.0 - 180.0) * 1e6;
        let lat = |y: f64| (PI * (1.0 - 2.0 * y / across)).sinh().atan().to_degrees() * 1e6;
        let (x0, y0) = (f64::from(x), f64::from(y));
        // Rounded outward, so the box holds the whole buffer.
        let west = lng(x0 - buffer).floor() as i64;
        let south = lat(y0 + 1.0 + buffer).floor() as i64;
        let east = lng(x0 + 1.0 + buffer).ceil() as i64;
        let north = lat(y0 - buffer).ceil() as i64;
        let bounds =
            Bounds::from_degrees(degrees(south), degrees(west), degrees(north), degrees(east))?;
        Some(Self { z, x, y, west, south, east, north, bounds })
    }

    /// How far to move what lies from `west` to `east`, as the cache holds it, to meet the box: a
    /// full turn either way for what lies across the antimeridian from the tile, else nothing.
    fn turn(&self, west: i64, east: i64) -> i64 {
        if east <= self.west {
            TURN
        } else if west >= self.east {
            -TURN
        } else {
            0
        }
    }

    /// `view`'s runs, clipped to the box, in the tile's units. One that rounds away is dropped.
    fn cells(&self, view: &View) -> Vec<mvt::Cell> {
        let mut cells = Vec::with_capacity(view.runs.len());
        // The last row's south edge, and its top and bottom in the tile: a row's runs come together,
        // so each latitude is projected once.
        let mut row: Option<(i32, i32, i32)> = None;
        for run in &view.runs {
            let (top, bottom) = match row {
                Some((south, top, bottom)) if south == run.lat => (top, bottom),
                _ => {
                    let south = i64::from(run.lat);
                    let north = south + i64::from(view.lat_step);
                    let (top, bottom) =
                        (self.y(north.min(self.north)), self.y(south.max(self.south)));
                    row = Some((run.lat, top, bottom));
                    (top, bottom)
                }
            };
            let west = i64::from(run.lng);
            let east = west + i64::from(run.cells) * i64::from(view.lng_step);
            let turn = self.turn(west, east);
            let left = self.x((west + turn).max(self.west));
            let right = self.x((east + turn).min(self.east));
            if left < right && top < bottom {
                cells.push(mvt::Cell { left, top, right, bottom, rgb: run.color.rgb() });
            }
        }
        cells
    }

    /// The gray grid over the stored `tiles`, clipped to the box, in the tile's units: one line per
    /// grid row and one per grid column, in one piece where stored tiles abut, so an edge two of
    /// them share is drawn once. A line drawn twice draws darker. A tile not stored gets no line
    /// inside it: there the phone does not know which cells are unheld.
    fn lines(&self, tiles: &[Tile], view: &View) -> Vec<mvt::Line> {
        let (lat_step, lng_step) = (i64::from(view.lat_step), i64::from(view.lng_step));
        let mut rows: Vec<Stretch> = Vec::new();
        let mut columns: Vec<Stretch> = Vec::new();
        for tile in tiles {
            let (lat, lng) = (i64::from(tile.lat) * DEGREE, i64::from(tile.lng) * DEGREE);
            let turn = self.turn(lng, lng + DEGREE);
            let (south, north) = (lat.max(self.south), (lat + DEGREE).min(self.north));
            let west = (lng + turn).max(self.west);
            let east = (lng + DEGREE + turn).min(self.east);
            if west < east {
                rows.extend(on_grid(south, north, lat_step).map(|at| (at, west, east)));
            }
            if south < north {
                // The grid counts from 0° in the cache's longitudes.
                let stored = on_grid(west - turn, east - turn, lng_step);
                columns.extend(stored.map(|at| (at + turn, south, north)));
            }
        }
        join(&mut rows);
        join(&mut columns);
        let rows = rows.iter().map(|&(lat, west, east)| {
            let y = self.y(lat);
            [(self.x(west), y), (self.x(east), y)]
        });
        let columns = columns.iter().map(|&(lng, south, north)| {
            let x = self.x(lng);
            [(x, self.y(south)), (x, self.y(north))]
        });
        rows.chain(columns).filter(|[from, to]| from != to).collect()
    }

    /// The world's side, in [`mvt::EXTENT`]'s units.
    fn world(&self) -> i64 {
        i64::from(mvt::EXTENT) << self.z
    }

    /// An unwrapped longitude in the tile's units. Whole numbers throughout: a turn's edge on each
    /// side of the antimeridian rounds alike.
    fn x(&self, lng: i64) -> i32 {
        let at = (2 * (lng + TURN / 2) * self.world() + TURN).div_euclid(2 * TURN);
        on_tile(at, self.x)
    }

    /// A latitude in the tile's units, which run south.
    fn y(&self, lat: i64) -> i32 {
        let sin = degrees(lat).to_radians().sin();
        let down = 0.5 - ((1.0 + sin) / (1.0 - sin)).ln() / (4.0 * PI);
        on_tile((down * self.world() as f64).round() as i64, self.y)
    }
}

/// `at`, in the world's units, from the corner of the tile numbered `index` along that axis. Held
/// inside the buffer: a box's edge is rounded outward to a micro-degree, which near the poles is
/// more than a unit.
fn on_tile(at: i64, index: u32) -> i32 {
    let (buffer, extent) = (i64::from(BUFFER), i64::from(mvt::EXTENT));
    (at - i64::from(index) * extent).clamp(-buffer, extent + buffer) as i32
}

/// A piece of a grid row or column: where the line lies, then where the piece starts and ends.
type Stretch = (i64, i64, i64);

/// The multiples of `step`, which is positive, from `low` to `high`, both included.
fn on_grid(low: i64, high: i64, step: i64) -> impl Iterator<Item = i64> {
    (-(-low).div_euclid(step)..=high.div_euclid(step)).map(move |index| index * step)
}

/// Sort `stretches`, and join every two of one line that overlap or abut.
fn join(stretches: &mut Vec<Stretch>) {
    stretches.sort_unstable();
    stretches.dedup_by(|next, last| {
        let joins = next.0 == last.0 && next.1 <= last.2;
        if joins {
            last.2 = last.2.max(next.2);
        }
        joins
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_merges_cells_when_its_whole_zoom_is_below_the_merge_zoom() {
        // A tile of zoom 6 is drawn to zoom 7, below 7.5. One of zoom 7 is drawn to 8, past it.
        let merging: Vec<u8> = (0..=TILE_MAX_ZOOM).filter(|&z| merged(z)).collect();
        assert_eq!(merging, [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn tile_box_rounds_an_edge_alike_when_two_tiles_hold_it() {
        // An edge just past a tile's side is in both tiles' buffers, one tile's side apart.
        let extent = mvt::EXTENT;
        for z in 6..=TILE_MAX_ZOOM {
            let last = (1_u32 << z) - 1;
            let middle = 1_u32 << (z - 1);
            let tile = |x: u32, y: u32| TileBox::new(z, x, y).expect("a tile");
            for micro in (-300..=300).step_by(7) {
                let (west, east) = (tile(middle - 1, middle), tile(middle, middle));
                assert_eq!(west.x(micro) - extent, east.x(micro), "zoom {z}, {micro}");
                let (north, south) = (tile(middle, middle - 1), tile(middle, middle));
                assert_eq!(north.y(micro) - extent, south.y(micro), "zoom {z}, {micro}");
                // 180° east of the last tile is 180° west of the first, a turn apart.
                let (last, first) = (tile(last, middle), tile(0, middle));
                let across = first.x(micro - TURN / 2);
                assert_eq!(last.x(micro + TURN / 2) - extent, across, "zoom {z}, {micro}");
            }
        }
    }

    #[test]
    fn tile_on_grid_gives_multiples_between_both_ends_when_ends_lie_off_and_on_the_grid() {
        let on = |low, high| on_grid(low, high, 20).collect::<Vec<_>>();
        assert_eq!(on(-41, 21), [-40, -20, 0, 20]);
        assert_eq!(on(-40, 20), [-40, -20, 0, 20]);
        assert!(on(1, 19).is_empty());
        assert!(on(40, 20).is_empty(), "a clip that left nothing");
    }

    #[test]
    fn tile_join_keeps_gaps_and_lines_apart_when_stretches_come_out_of_order() {
        let mut stretches =
            vec![(20, 1, 2), (0, 3, 4), (0, 1, 2), (0, 0, 1), (0, 0, 1), (20, 5, 6)];
        join(&mut stretches);
        assert_eq!(stretches, [(0, 0, 2), (0, 3, 4), (20, 1, 2), (20, 5, 6)]);
    }
}
