//! The streets on the Map: water as filled spans, then waterways and roads as lines, from the
//! tiles `crate::streets` holds decoded.
//!
//! **Integers alone.** A tile's points are [`World`] pixels from its corner, so a frame shifts and
//! scales them into sixteenths of a screen pixel and never touches a float: the Pager has no
//! floating-point unit, and a dense view holds tens of thousands of points.
//!
//! **Water is filled by scanline**, even-odd per feature so a lake's island stays dry, into a
//! mask of the screen, then painted as one 1-px-tall span per run of a row. pagerctl has no
//! polygon fill, and a span per run is the fewest items that cover the water exactly.
//!
//! **Lines are cheap to paint**, as the trail's are: a step under a pixel is skipped, carried
//! across a line's points, and every line is clipped to the screen here, since pagerctl walks
//! each pixel of a line, those off the screen included. A feature whose box misses the screen is
//! skipped before its points are. A road wider than a pixel is that many lines a pixel apart, and
//! each counts against [`STREET_ITEMS`].
//!
//! **A frame keeps to [`STREET_ITEMS`].** The classes by zoom (`crate::map`) keep a dense view
//! near it; past it, the least important kinds are dropped whole, minor roads first, then rail,
//! waterways, secondary and tertiary roads, water, and trunk and primary roads, so what is drawn of
//! a kind is drawn everywhere on the screen. Motorways always draw.

use pagerctl::Color;

use super::{HEIGHT, Item, WIDTH, palette};
use crate::map::{Camera, REF_ZOOM, STREET_ITEMS, WIDE_MINOR_ZOOM, WIDE_ROAD_ZOOM, World};
use crate::streets::tile::{Point, Shape};
use crate::streets::{Decoded, Kind};

/// The fraction bits of a screen coordinate: sixteenths of a pixel.
const SUB: u32 = 4;

/// One screen pixel, in sixteenths.
const ONE: i64 = 1 << SUB;

/// The kinds dropped, in turn, from a frame past [`STREET_ITEMS`]. Motorways are never dropped.
const DROPPED_FIRST: [Kind; 6] =
    [Kind::Minor, Kind::Rail, Kind::Waterway, Kind::Secondary, Kind::Water, Kind::Major];

/// The streets' items for one frame.
#[derive(Debug, Default)]
pub(super) struct Drawn {
    /// The water's spans, drawn first.
    pub water: Vec<Item>,
    /// The waterways and roads, least first, drawn over the territories' fills.
    pub lines: Vec<Item>,
}

impl Drawn {
    /// Whether nothing is drawn.
    pub fn is_empty(&self) -> bool {
        self.water.is_empty() && self.lines.is_empty()
    }
}

/// Where each line of a wide road runs, in pixels across its run: the middle, then each side.
const ACROSS: [i64; 3] = [0, 1, -1];

/// A line kind's width in pixels at `zoom`, and its color.
const fn look(kind: Kind, zoom: u8) -> (usize, Color) {
    let road = if zoom >= WIDE_ROAD_ZOOM { 3 } else { 2 };
    match kind {
        Kind::Motorway => (road, palette::MOTORWAY),
        Kind::Major | Kind::Secondary => (road, palette::MAJOR_ROAD),
        Kind::Minor => (if zoom >= WIDE_MINOR_ZOOM { 2 } else { 1 }, palette::MINOR_ROAD),
        Kind::Rail => (1, palette::RAIL),
        Kind::Waterway | Kind::Water => (1, palette::WATERWAY),
    }
}

/// The streets `tiles` hold, each at its corner, as `camera` sees them.
pub(super) fn streets(camera: &Camera, tiles: &[(World, &Decoded)]) -> Drawn {
    if tiles.is_empty() {
        return Drawn::default();
    }
    let view = View::of(camera);
    let mut water = water(&view, tiles);
    let mut lines: Vec<(Kind, Vec<Item>)> =
        Kind::LINES.iter().map(|&kind| (kind, lines(&view, tiles, kind, camera.zoom))).collect();
    let mut total = water.len() + lines.iter().map(|(_, items)| items.len()).sum::<usize>();
    for dropped in DROPPED_FIRST {
        if total <= STREET_ITEMS {
            break;
        }
        let items = if dropped == Kind::Water {
            &mut water
        } else {
            match lines.iter_mut().find(|(kind, _)| *kind == dropped) {
                Some((_, items)) => items,
                None => continue,
            }
        };
        total -= items.len();
        items.clear();
    }
    Drawn { water, lines: lines.into_iter().flat_map(|(_, items)| items).collect() }
}

/// The camera's transform from a tile's points to sixteenths of a screen pixel.
struct View {
    center: World,
    shift: u32,
}

impl View {
    fn of(camera: &Camera) -> Self {
        let shift = u32::from(REF_ZOOM.saturating_sub(camera.zoom)).saturating_sub(SUB);
        Self { center: camera.center, shift }
    }

    /// `p` of the tile cornered at `origin`, in sixteenths of a screen pixel.
    const fn at(&self, origin: World, p: Point) -> (i64, i64) {
        (
            ((origin.x + p.x as i64 - self.center.x) >> self.shift) + ((WIDTH as i64 / 2) << SUB),
            ((origin.y + p.y as i64 - self.center.y) >> self.shift) + ((HEIGHT as i64 / 2) << SUB),
        )
    }

    /// Whether `shape`'s box, grown by a pixel, meets the screen.
    fn meets(&self, origin: World, shape: &Shape) -> bool {
        let (left, top) = self.at(origin, shape.min);
        let (right, bottom) = self.at(origin, shape.max);
        right >= -ONE
            && bottom >= -ONE
            && left <= i64::from(WIDTH) * ONE
            && top <= i64::from(HEIGHT) * ONE
    }
}

/// `n / d` rounded up, for a positive `d`.
const fn ceil_div(n: i64, d: i64) -> i64 {
    -(-n).div_euclid(d)
}

/// The water in `tiles`, as 1-px-tall spans merged per row.
fn water(view: &View, tiles: &[(World, &Decoded)]) -> Vec<Item> {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let mut mask: Option<Vec<bool>> = None;
    let mut rows: Vec<Vec<i64>> = vec![Vec::new(); h];
    for &(origin, decoded) in tiles {
        for shape in decoded.shapes(Kind::Water) {
            if !view.meets(origin, shape) {
                continue;
            }
            let (mut first_row, mut last_row) = (h, 0);
            for ring in &shape.parts {
                for pair in ring.windows(2) {
                    let (x0, y0) = view.at(origin, pair[0]);
                    let (x1, y1) = view.at(origin, pair[1]);
                    if y0 == y1 {
                        continue;
                    }
                    // The rows whose pixel centers the edge crosses, half-open at its top.
                    let (lo, hi) = (y0.min(y1), y0.max(y1));
                    let first = ceil_div(lo - ONE / 2, ONE).clamp(0, h as i64) as usize;
                    let last = ceil_div(hi - ONE / 2, ONE).clamp(0, h as i64) as usize;
                    for (row, xs) in rows.iter_mut().enumerate().take(last).skip(first) {
                        let cy = row as i64 * ONE + ONE / 2;
                        xs.push(x0 + (cy - y0) * (x1 - x0) / (y1 - y0));
                    }
                    first_row = first_row.min(first);
                    last_row = last_row.max(last);
                }
            }
            let mask = mask.get_or_insert_with(|| vec![false; w * h]);
            for (row, xs) in rows.iter_mut().enumerate().take(last_row).skip(first_row) {
                xs.sort_unstable();
                for pair in xs.as_chunks::<2>().0 {
                    let a = ceil_div(pair[0] - ONE / 2, ONE).clamp(0, w as i64) as usize;
                    let b = ceil_div(pair[1] - ONE / 2, ONE).clamp(0, w as i64) as usize;
                    mask[row * w + a..row * w + b].fill(true);
                }
                xs.clear();
            }
        }
    }
    let Some(mask) = mask else { return Vec::new() };
    let mut spans = Vec::new();
    for (row, line) in mask.chunks_exact(w).enumerate() {
        let mut col = 0;
        while col < w {
            if !line[col] {
                col += 1;
                continue;
            }
            let start = col;
            while col < w && line[col] {
                col += 1;
            }
            spans.push(Item::Fill {
                x: start as i32,
                y: row as i32,
                w: (col - start) as i32,
                h: 1,
                color: palette::WATER,
            });
        }
    }
    spans
}

/// The lines of `kind` in `tiles` at `zoom`, clipped to the screen.
fn lines(view: &View, tiles: &[(World, &Decoded)], kind: Kind, zoom: u8) -> Vec<Item> {
    let (width, color) = look(kind, zoom);
    let mut items = Vec::new();
    for &(origin, decoded) in tiles {
        for shape in decoded.shapes(kind) {
            if !view.meets(origin, shape) {
                continue;
            }
            for part in &shape.parts {
                let mut from: Option<(i64, i64)> = None;
                for &point in part {
                    let at = view.at(origin, point);
                    let Some(start) = from else {
                        from = Some(at);
                        continue;
                    };
                    let (dx, dy) = (at.0 - start.0, at.1 - start.1);
                    if dx.abs() < ONE && dy.abs() < ONE {
                        continue;
                    }
                    // Each pixel of the width, across the line's run.
                    let (ox, oy) = if dx.abs() >= dy.abs() { (0, ONE) } else { (ONE, 0) };
                    for &k in ACROSS.iter().take(width) {
                        let (ox, oy) = (ox * k, oy * k);
                        clipped(
                            &mut items,
                            (start.0 + ox, start.1 + oy),
                            (at.0 + ox, at.1 + oy),
                            color,
                        );
                    }
                    from = Some(at);
                }
            }
        }
    }
    items
}

/// The line from `a` to `b`, in sixteenths of a pixel, clipped to the screen (Cohen–Sutherland, in
/// integers), or nothing when it misses it.
fn clipped(items: &mut Vec<Item>, mut a: (i64, i64), mut b: (i64, i64), color: Color) {
    let (right, bottom) = (i64::from(WIDTH - 1) * ONE, i64::from(HEIGHT - 1) * ONE);
    let code = |(x, y): (i64, i64)| {
        u8::from(x < 0)
            | u8::from(x > right) << 1
            | u8::from(y < 0) << 2
            | u8::from(y > bottom) << 3
    };
    // Each end moves onto an edge at most twice, and rounding may ask once more.
    for _ in 0..8 {
        let (ca, cb) = (code(a), code(b));
        if ca | cb == 0 {
            let px = |v: i64| ((v + ONE / 2) >> SUB) as i32;
            let (x0, y0, x1, y1) = (px(a.0), px(a.1), px(b.0), px(b.1));
            items.push(Item::Line { x0, y0, x1, y1, color });
            return;
        }
        if ca & cb != 0 {
            return;
        }
        let (out, p, q) = if ca != 0 { (ca, a, b) } else { (cb, b, a) };
        let moved = if out & 1 != 0 {
            (0, p.1 + (q.1 - p.1) * (0 - p.0) / (q.0 - p.0))
        } else if out & 2 != 0 {
            (right, p.1 + (q.1 - p.1) * (right - p.0) / (q.0 - p.0))
        } else if out & 4 != 0 {
            (p.0 + (q.0 - p.0) * (0 - p.1) / (q.1 - p.1), 0)
        } else {
            (p.0 + (q.0 - p.0) * (bottom - p.1) / (q.1 - p.1), bottom)
        };
        if ca != 0 {
            a = moved;
        } else {
            b = moved;
        }
    }
}
