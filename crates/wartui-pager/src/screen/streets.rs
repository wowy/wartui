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
//! across a line's points, steps that run on in the same direction on the screen's pixels are one
//! line, and every line is clipped to the screen here, since pagerctl walks each pixel of a line,
//! those off the screen included. A feature whose box misses the screen is skipped before its
//! points are. A road wider than a pixel is that many lines a pixel apart, and each counts against
//! [`STREET_ITEMS`].
//!
//! **A frame keeps to [`STREET_ITEMS`], spent from the screen's center out.** Motorways and trunk
//! and primary roads always draw. Every other piece, a line or a water span, waits its turn by its
//! distance from the center, the less important kinds [`TIER_PX`] farther back each: secondary and
//! tertiary roads and water, then rail and waterways, then minor roads. So past the budget the
//! screen's edges lose minor roads first, and the center keeps every kind the zoom draws. A
//! tile that arrives later, at an edge, adds pieces behind the center's, so it never takes streets
//! away from where the operator is, and the order is the same every frame.

use pagerctl::Color;

use super::{HEIGHT, Item, WIDTH, palette};
use crate::map::{Camera, REF_ZOOM, STREET_ITEMS, TIER_PX, WIDE_MINOR_ZOOM, WIDE_ROAD_ZOOM, World};
use crate::streets::tile::{Point, Shape};
use crate::streets::{Decoded, Kind};

/// The fraction bits of a screen coordinate: sixteenths of a pixel.
const SUB: u32 = 4;

/// One screen pixel, in sixteenths.
const ONE: i64 = 1 << SUB;

/// How far back `kind` waits for the budget, in screen pixels, or `None` when it always draws.
const fn behind(kind: Kind) -> Option<i64> {
    match kind {
        Kind::Motorway | Kind::Major => None,
        Kind::Secondary | Kind::Water => Some(0),
        Kind::Rail | Kind::Waterway => Some(TIER_PX),
        Kind::Minor => Some(2 * TIER_PX),
    }
}

/// One kind's items in pieces, each piece a line at one step with its width, or a water span,
/// and how far it lies from the screen's center.
#[derive(Default)]
struct Pieces {
    items: Vec<Item>,
    /// Each piece's distance from the center in screen pixels, and where its items end.
    ends: Vec<(i64, usize)>,
}

impl Pieces {
    /// The items pushed since the last piece are one, `far` from the center.
    fn close(&mut self, far: i64) {
        let start = self.ends.last().map_or(0, |&(_, end)| end);
        if self.items.len() > start {
            self.ends.push((far, self.items.len()));
        }
    }

    /// Its items, only the pieces `kept` names, in order.
    fn kept(self, kept: &[bool]) -> Vec<Item> {
        let mut start = 0;
        let mut items = Vec::with_capacity(self.items.len());
        for (&(_, end), &keep) in self.ends.iter().zip(kept) {
            if keep {
                items.extend_from_slice(&self.items[start..end]);
            }
            start = end;
        }
        items
    }
}

/// `v`, in sixteenths, rounded to a whole pixel.
const fn px(v: i64) -> i64 {
    (v + ONE / 2) >> SUB
}

/// How far the box from (`left`, `top`) to (`right`, `bottom`), in sixteenths of a pixel, lies
/// from the screen's center, in pixels: about its distance, without a square root.
const fn far(left: i64, top: i64, right: i64, bottom: i64) -> i64 {
    let (cx, cy) = ((WIDTH as i64 / 2) << SUB, (HEIGHT as i64 / 2) << SUB);
    let dx = max(max(left - cx, cx - right), 0);
    let dy = max(max(top - cy, cy - bottom), 0);
    (max(dx, dy) + min(dx, dy) / 2) >> SUB
}

const fn max(a: i64, b: i64) -> i64 {
    if a > b { a } else { b }
}

const fn min(a: i64, b: i64) -> i64 {
    if a < b { a } else { b }
}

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
    let mut kinds = vec![(Kind::Water, water(&view, tiles))];
    kinds.extend(Kind::LINES.iter().map(|&kind| (kind, lines(&view, tiles, kind, camera.zoom))));
    let kept = spend(&kinds);
    let mut drawn = kinds.into_iter().zip(kept).map(|((_, pieces), kept)| pieces.kept(&kept));
    let water = drawn.next().unwrap_or_default();
    Drawn { water, lines: drawn.flatten().collect() }
}

/// Which pieces of `kinds` a frame draws: all of them when they fit [`STREET_ITEMS`], else those
/// that always draw, then the rest nearest the center first, each kind as far back as it waits,
/// until the next would not fit.
fn spend(kinds: &[(Kind, Pieces)]) -> Vec<Vec<bool>> {
    let total: usize = kinds.iter().map(|(_, pieces)| pieces.items.len()).sum();
    let mut kept: Vec<Vec<bool>> =
        kinds.iter().map(|(_, pieces)| vec![true; pieces.ends.len()]).collect();
    if total <= STREET_ITEMS {
        return kept;
    }
    let always: usize = kinds
        .iter()
        .filter(|(kind, _)| behind(*kind).is_none())
        .map(|(_, pieces)| pieces.items.len())
        .sum();
    let mut waiting: Vec<(i64, usize, usize, usize)> = Vec::new();
    for (k, (kind, pieces)) in kinds.iter().enumerate() {
        let Some(back) = behind(*kind) else { continue };
        let mut start = 0;
        for (i, &(far, end)) in pieces.ends.iter().enumerate() {
            waiting.push((far + back, k, i, end - start));
            start = end;
        }
        kept[k].fill(false);
    }
    // Stable, so pieces as far back keep their kind's and their own order.
    waiting.sort_by_key(|&(key, ..)| key);
    let mut left = STREET_ITEMS.saturating_sub(always);
    for (_, k, i, items) in waiting {
        if items > left {
            break;
        }
        left -= items;
        kept[k][i] = true;
    }
    kept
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

/// The water in `tiles`, as 1-px-tall spans merged per row, a piece each.
fn water(view: &View, tiles: &[(World, &Decoded)]) -> Pieces {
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
    let Some(mask) = mask else { return Pieces::default() };
    let mut spans = Pieces::default();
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
            spans.items.push(Item::Fill {
                x: start as i32,
                y: row as i32,
                w: (col - start) as i32,
                h: 1,
                color: palette::WATER,
            });
            let (left, right) = ((start as i64) << SUB, ((col - 1) as i64) << SUB);
            let y = (row as i64) << SUB;
            spans.close(far(left, y, right, y));
        }
    }
    spans
}

/// The lines of `kind` in `tiles` at `zoom`, clipped to the screen, a piece per line drawn.
fn lines(view: &View, tiles: &[(World, &Decoded)], kind: Kind, zoom: u8) -> Pieces {
    let (width, color) = look(kind, zoom);
    let mut pieces = Pieces::default();
    for &(origin, decoded) in tiles {
        for shape in decoded.shapes(kind) {
            if !view.meets(origin, shape) {
                continue;
            }
            for part in &shape.parts {
                // The line not yet drawn: where it starts, and where it ends so far.
                let mut start: Option<(i64, i64)> = None;
                let mut end: Option<(i64, i64)> = None;
                for &point in part {
                    let at = view.at(origin, point);
                    let Some(from) = start else {
                        start = Some(at);
                        continue;
                    };
                    let last = end.unwrap_or(from);
                    if (at.0 - last.0).abs() < ONE && (at.1 - last.1).abs() < ONE {
                        continue;
                    }
                    if let Some(last) = end
                        && !runs_on(from, last, at)
                    {
                        draw(&mut pieces, from, last, width, color);
                        start = Some(last);
                    }
                    end = Some(at);
                }
                if let (Some(from), Some(to)) = (start, end) {
                    draw(&mut pieces, from, to, width, color);
                }
            }
        }
    }
    pieces
}

/// Whether the step from `b` to `c` runs on in the same direction as the line from `a` to `b`, on
/// the screen's pixels, so one line from `a` to `c` draws both.
const fn runs_on(a: (i64, i64), b: (i64, i64), c: (i64, i64)) -> bool {
    let (u, v) = ((px(b.0) - px(a.0), px(b.1) - px(a.1)), (px(c.0) - px(b.0), px(c.1) - px(b.1)));
    u.0 * v.1 == u.1 * v.0 && u.0 * v.0 + u.1 * v.1 > 0
}

/// The line from `a` to `b`, `width` pixels wide across its run, onto `pieces` as one piece.
fn draw(pieces: &mut Pieces, a: (i64, i64), b: (i64, i64), width: usize, color: Color) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (ox, oy) = if dx.abs() >= dy.abs() { (0, ONE) } else { (ONE, 0) };
    for &k in ACROSS.iter().take(width) {
        let (ox, oy) = (ox * k, oy * k);
        clipped(&mut pieces.items, (a.0 + ox, a.1 + oy), (b.0 + ox, b.1 + oy), color);
    }
    pieces.close(far(min(a.0, b.0), min(a.1, b.1), max(a.0, b.0), max(a.1, b.1)));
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
            let px = |v: i64| px(v) as i32;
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
