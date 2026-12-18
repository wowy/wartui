//! A street tile: which tiles a camera's screen meets, and one decoded into what the map draws,
//! projected once.
//!
//! **A tile is projected once, as it is decoded**, into [`World`] pixels from its own corner, so
//! a frame only shifts and scales integers: the Pager has no floating-point unit. A point lands
//! exactly, since a tile's side in [`World`] pixels is a power of two its extent divides. Offsets
//! from the corner fit an `i32`, half the memory of a [`World`] point.
//!
//! **A line is simplified once, as it is projected** ([`simplify`]), to within a pixel at the one
//! zoom that draws the tile, keeping its ends. OpenStreetMap's roads carry many points per bend a
//! pixel wide, and each step left is an item a frame paints: on real tiles this draws 40 to 55%
//! fewer road items, and a dense city's frame then fits its budget whole. A ring drops
//! only the points within half a pixel of the last one kept: water is filled by row, so its points
//! cost a frame time but no items.
//!
//! **What is kept is what the map draws at the tile's zoom**: water, waterways, and the road
//! classes [`road`] names for it, as the phone's style draws them. Every other layer and class is
//! skipped unread.

use std::collections::BTreeMap;

use super::mvt::{self, Geom};
use crate::map::{
    Camera, MINOR_ZOOM, RAIL_ZOOM, REF_ZOOM, SECONDARY_ZOOM, TERTIARY_ZOOM, WORLD_WIDTH, World,
    street_zoom,
};

/// A street tile's place: its zoom, column and row, on 512-px tiles. No `Debug`: a tile says
/// where the operator was.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileId {
    /// Its zoom.
    pub z: u8,
    /// Its column, west to east.
    pub x: u32,
    /// Its row, north to south.
    pub y: u32,
}

impl TileId {
    /// Its side, in [`World`] pixels.
    #[must_use]
    pub const fn side(self) -> i64 {
        WORLD_WIDTH >> self.z
    }

    /// The view zoom that draws it: one above its own.
    #[must_use]
    pub const fn view_zoom(self) -> u8 {
        self.z + 1
    }
}

/// A tile the screen meets, and where its corner lies for the camera: a whole turn east or west of
/// its own across the antimeridian.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    /// The tile.
    pub tile: TileId,
    /// Its north-west corner, near the camera.
    pub origin: World,
}

/// The street tiles `camera`'s screen meets, at [`street_zoom`] of its zoom, nearest the screen's
/// center first.
#[must_use]
pub fn cover(camera: &Camera) -> Vec<Placed> {
    let z = street_zoom(camera.zoom);
    let side = WORLD_WIDTH >> z;
    let rows = 1i64 << z;
    let span = camera.span(0);
    let (x0, x1) = (span.min.x.div_euclid(side), (span.max.x - 1).div_euclid(side));
    let y0 = span.min.y.div_euclid(side).max(0);
    let y1 = (span.max.y - 1).div_euclid(side).min(rows - 1);
    let mut placed: Vec<(i64, Placed)> = Vec::new();
    for ty in y0..=y1 {
        for tx in x0..=x1 {
            let origin = World { x: tx * side, y: ty * side };
            let tile = TileId { z, x: tx.rem_euclid(rows) as u32, y: ty as u32 };
            // From the screen's center to the tile's middle, east-west plus north-south.
            let far = (origin.x + side / 2 - camera.center.x).abs()
                + (origin.y + side / 2 - camera.center.y).abs();
            placed.push((far, Placed { tile, origin }));
        }
    }
    // Ties by place, north to south then west to east, so the order is total.
    placed.sort_by_key(|&(far, placed)| (far, placed.origin.y, placed.origin.x));
    placed.into_iter().map(|(_, placed)| placed).collect()
}

/// What the map draws a feature as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A water body, filled.
    Water,
    /// A river or a stream.
    Waterway,
    /// A railway.
    Rail,
    /// A minor road, a service road or a track.
    Minor,
    /// A secondary or tertiary road, drawn as a major road.
    Secondary,
    /// A trunk or primary road.
    Major,
    /// A motorway.
    Motorway,
}

impl Kind {
    /// The kinds drawn as lines, in the order they are drawn: the least first, so the greater
    /// cross over them.
    pub const LINES: [Self; 6] =
        [Self::Waterway, Self::Rail, Self::Minor, Self::Secondary, Self::Major, Self::Motorway];
}

/// The road class `class` as the map draws it at view zoom `zoom`, or `None` when it draws none.
#[must_use]
pub fn road(class: &str, zoom: u8) -> Option<Kind> {
    match class {
        "motorway" => Some(Kind::Motorway),
        "trunk" | "primary" => Some(Kind::Major),
        "secondary" if zoom >= SECONDARY_ZOOM => Some(Kind::Secondary),
        "tertiary" if zoom >= TERTIARY_ZOOM => Some(Kind::Secondary),
        "rail" if zoom >= RAIL_ZOOM => Some(Kind::Rail),
        "minor" | "service" | "track" if zoom >= MINOR_ZOOM => Some(Kind::Minor),
        _ => None,
    }
}

/// A point of a tile, in [`World`] pixels from its north-west corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// Pixels east.
    pub x: i32,
    /// Pixels south.
    pub y: i32,
}

/// A feature, projected: its parts, and the box they fill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    /// The north-west corner of its box.
    pub min: Point,
    /// The south-east corner of its box.
    pub max: Point,
    /// Its lines, or its rings, each exterior followed by its holes and closed on its first point.
    pub parts: Vec<Vec<Point>>,
}

/// A tile, decoded and projected: its shapes by kind.
#[derive(Default)]
pub struct Decoded {
    shapes: BTreeMap<Kind, Vec<Shape>>,
}

impl Decoded {
    /// Its shapes of `kind`.
    #[must_use]
    pub fn shapes(&self, kind: Kind) -> &[Shape] {
        self.shapes.get(&kind).map_or(&[], Vec::as_slice)
    }

    /// Whether it holds nothing the map draws.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shapes.values().all(Vec::is_empty)
    }
}

/// The tile `tile`, as `bytes` hold it, gzipped or not, decoded and projected.
///
/// # Errors
/// When the bytes do not read as a tile ([`mvt::Error`]).
pub fn decode(bytes: &[u8], tile: TileId) -> Result<Decoded, mvt::Error> {
    let body = mvt::inflate(bytes)?;
    let zoom = tile.view_zoom();
    let side = tile.side();
    // A screen pixel at the zoom that draws the tile.
    let pixel = 1i64 << REF_ZOOM.saturating_sub(zoom);
    let mut decoded = Decoded::default();
    for layer in mvt::layers(&body)? {
        let wanted = match layer.name {
            "water" => Geom::Polygon,
            "waterway" | "transportation" => Geom::Line,
            _ => continue,
        };
        let extent = i64::from(layer.extent);
        for feature in layer.features() {
            let feature = feature?;
            if feature.geom != wanted {
                continue;
            }
            let kind = match layer.name {
                "water" if feature.tag("brunnel")? == Some("tunnel") => continue,
                "water" => Kind::Water,
                "waterway" => Kind::Waterway,
                _ => match feature.tag("class")?.and_then(|class| road(class, zoom)) {
                    Some(kind) => kind,
                    None => continue,
                },
            };
            let rings = wanted == Geom::Polygon;
            if let Some(shape) = project(&feature.parts()?, side, extent, pixel, rings) {
                decoded.shapes.entry(kind).or_default().push(shape);
            }
        }
    }
    Ok(decoded)
}

/// `parts`, in a layer's units over `extent`, as a [`Shape`] in a tile of `side` [`World`]
/// pixels whose screen pixel is `pixel` of them: a line simplified to within a pixel, a ring with
/// the points within half a pixel of the last kept dropped. `None` when no part keeps enough
/// points: two for a line, three for a ring.
fn project(
    parts: &[Vec<(i32, i32)>],
    side: i64,
    extent: i64,
    pixel: i64,
    rings: bool,
) -> Option<Shape> {
    let near = if rings { pixel / 2 } else { 0 };
    let at = |v: i32| {
        let v = (i64::from(v) * side).div_euclid(extent);
        v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    };
    let fewest = if rings { 3 } else { 2 };
    let mut min = Point { x: i32::MAX, y: i32::MAX };
    let mut max = Point { x: i32::MIN, y: i32::MIN };
    let mut kept = Vec::with_capacity(parts.len());
    for part in parts {
        let mut points: Vec<Point> = Vec::with_capacity(part.len());
        for (i, &(x, y)) in part.iter().enumerate() {
            let point = Point { x: at(x), y: at(y) };
            let last = i + 1 == part.len();
            if let Some(&prev) = points.last() {
                let close = (i64::from(point.x) - i64::from(prev.x)).abs() < near
                    && (i64::from(point.y) - i64::from(prev.y)).abs() < near;
                if close && !last {
                    continue;
                }
                if point == prev {
                    continue;
                }
            }
            points.push(point);
        }
        if !rings {
            points = simplify(&points, pixel);
        }
        if points.len() < fewest {
            continue;
        }
        for point in &points {
            min = Point { x: min.x.min(point.x), y: min.y.min(point.y) };
            max = Point { x: max.x.max(point.x), y: max.y.max(point.y) };
        }
        kept.push(points);
    }
    (!kept.is_empty()).then_some(Shape { min, max, parts: kept })
}

/// `points` simplified by Douglas–Peucker: the fewest of them, ends kept, such that every point
/// dropped lies within `tolerance` of the line kept between its neighbors. In integers, since the
/// Pager has no floating-point unit.
#[must_use]
pub fn simplify(points: &[Point], tolerance: i64) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    let (first, last) = (0, points.len() - 1);
    keep[first] = true;
    keep[last] = true;
    let mut spans = vec![(first, last)];
    while let Some((a, b)) = spans.pop() {
        let mut farthest = None;
        for i in a + 1..b {
            let far = off_line(points[i], points[a], points[b]);
            if farthest.is_none_or(|(_, most)| far > most) {
                farthest = Some((i, far));
            }
        }
        let Some((i, far)) = farthest else { continue };
        let reach = i128::from(tolerance);
        if far > reach * reach {
            keep[i] = true;
            spans.push((a, i));
            spans.push((i, b));
        }
    }
    points.iter().zip(keep).filter_map(|(&point, kept)| kept.then_some(point)).collect()
}

/// The square of `p`'s distance from the segment from `a` to `b`, rounded down.
fn off_line(p: Point, a: Point, b: Point) -> i128 {
    let d = |from: Point, to: Point| {
        (i128::from(to.x) - i128::from(from.x), i128::from(to.y) - i128::from(from.y))
    };
    let (ab, ap) = (d(a, b), d(a, p));
    let length = ab.0 * ab.0 + ab.1 * ab.1;
    let along = ab.0 * ap.0 + ab.1 * ap.1;
    if length == 0 || along <= 0 {
        return ap.0 * ap.0 + ap.1 * ap.1;
    }
    if along >= length {
        let bp = d(b, p);
        return bp.0 * bp.0 + bp.1 * bp.1;
    }
    let cross = ab.0 * ap.1 - ab.1 * ap.0;
    cross * cross / length
}
