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
//! **A frame draws every street the zoom allows up to [`STREET_ITEMS`]**, which a dense city's
//! view stays well inside. A view past it is trimmed by whole tile ([`StreetTrim`]): the tile
//! whose middle lies farthest from the screen's center loses its minor roads first, then the next
//! farthest, then each in turn loses rail and waterways, then secondary and tertiary roads and
//! water. Motorways and trunk and primary roads always draw.
//!
//! **A trim holds while the view does.** A frame is drawn several times a second, and the camera
//! follows the position, so a trim planned afresh each frame would move its edge with every fix.
//! A trim is kept, and its tiles trimmed alike, until the camera moves more than a quarter of the
//! screen, the zoom changes, or a tile arrives or leaves. The caller keeps it between frames, so
//! drawing stays a function of what it is given. Every order that reaches a frame is total: tiles
//! by distance then place, and pieces in their tile's, kind's and feature's order.

use pagerctl::Color;

use super::{HEIGHT, Item, WIDTH, palette};
use crate::map::{
    Camera, REF_ZOOM, STREET_ITEMS, WIDE_MINOR_ZOOM, WIDE_ROAD_ZOOM, WORLD_WIDTH, World,
    street_zoom,
};
use crate::streets::tile::{Point, Shape};
use crate::streets::{Decoded, Kind};

/// The fraction bits of a screen coordinate: sixteenths of a pixel.
const SUB: u32 = 4;

/// One screen pixel, in sixteenths.
const ONE: i64 = 1 << SUB;

/// The tier `kind` is trimmed in, the first first, or `None` when it always draws.
const fn tier(kind: Kind) -> Option<u8> {
    match kind {
        Kind::Motorway | Kind::Major => None,
        Kind::Minor => Some(0),
        Kind::Rail | Kind::Waterway => Some(1),
        Kind::Secondary | Kind::Water => Some(2),
    }
}

/// How many tiers a tile can be trimmed of.
const TIERS: usize = 3;

/// One kind's items in pieces, each piece a line at one step with its width, or a water span,
/// and the tile it comes from.
#[derive(Default)]
struct Pieces {
    items: Vec<Item>,
    /// Each piece's tile, by its place in the frame's tiles, and where its items end.
    ends: Vec<(usize, usize)>,
}

impl Pieces {
    /// The items pushed since the last piece are one, from the frame's tile `tile`.
    fn close(&mut self, tile: usize) {
        let start = self.ends.last().map_or(0, |&(_, end)| end);
        if self.items.len() > start {
            self.ends.push((tile, self.items.len()));
        }
    }

    /// Its items from tiles `kept` keeps, in order.
    fn kept(self, kept: impl Fn(usize) -> bool) -> Vec<Item> {
        let mut start = 0;
        let mut items = Vec::with_capacity(self.items.len());
        for &(tile, end) in &self.ends {
            if kept(tile) {
                items.extend_from_slice(&self.items[start..end]);
            }
            start = end;
        }
        items
    }

    /// How many of its items come from each of `tiles` tiles.
    fn by_tile(&self, tiles: usize) -> Vec<usize> {
        let mut counts = vec![0; tiles];
        let mut start = 0;
        for &(tile, end) in &self.ends {
            counts[tile] += end - start;
            start = end;
        }
        counts
    }
}

/// `v`, in sixteenths, rounded to a whole pixel.
const fn px(v: i64) -> i64 {
    (v + ONE / 2) >> SUB
}

/// What a frame past [`STREET_ITEMS`] leaves out, tile by tile, and the view it was planned for.
/// The caller keeps it from one frame to the next (the module's `//!`). No `Debug`: it holds
/// places.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct StreetTrim {
    /// The camera's zoom when planned.
    zoom: u8,
    /// The camera's center when planned.
    center: World,
    /// Each tile drawn, by its corner, north to south then west to east, and how many tiers it
    /// leaves out.
    tiles: Vec<(World, u8)>,
}

impl StreetTrim {
    /// Whether it still holds for `camera` over the tiles cornered at `corners`, in its order.
    fn holds(&self, camera: &Camera, corners: &[World]) -> bool {
        let scale = 1i64 << REF_ZOOM.saturating_sub(camera.zoom);
        let (dx, dy) = (camera.center.x - self.center.x, camera.center.y - self.center.y);
        self.zoom == camera.zoom
            && self.tiles.len() == corners.len()
            && self.tiles.iter().zip(corners).all(|((held, _), corner)| held == corner)
            && dx.abs() <= i64::from(WIDTH) / 4 * scale
            && dy.abs() <= i64::from(HEIGHT) / 4 * scale
    }

    /// The tiers the tile cornered at `corner` leaves out.
    fn dropped(&self, corner: World) -> u8 {
        self.tiles.iter().find(|(held, _)| *held == corner).map_or(0, |&(_, dropped)| dropped)
    }

    /// The trim for `camera` over the tiles cornered at `corners`, in [`Self`]'s order, which hold
    /// `always` items that always draw and `items[tile][tier]` that can be left out: none when
    /// they fit [`STREET_ITEMS`], else the farthest tiles' least tiers first until they do.
    fn plan(camera: &Camera, corners: &[World], always: usize, items: &[[usize; TIERS]]) -> Self {
        let mut tiles: Vec<(World, u8)> = corners.iter().map(|&corner| (corner, 0)).collect();
        let mut total = always + items.iter().flatten().sum::<usize>();
        if total > STREET_ITEMS {
            let half = (WORLD_WIDTH >> street_zoom(camera.zoom)) / 2;
            let far = |corner: World| {
                let dx = (corner.x + half - camera.center.x).abs();
                let dy = (corner.y + half - camera.center.y).abs();
                dx.max(dy) + dx.min(dy) / 2
            };
            // The farthest first; ties by place, so the order is the same every time.
            let mut order: Vec<usize> = (0..tiles.len()).collect();
            order
                .sort_by_key(|&t| (std::cmp::Reverse(far(corners[t])), corners[t].y, corners[t].x));
            let steps =
                (1..=TIERS as u8).flat_map(|left_out| order.iter().map(move |&t| (t, left_out)));
            for (t, left_out) in steps {
                if total <= STREET_ITEMS {
                    break;
                }
                total -= items[t][usize::from(left_out - 1)];
                tiles[t].1 = left_out;
            }
        }
        Self { zoom: camera.zoom, center: camera.center, tiles }
    }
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

/// The streets `tiles` hold, each at its corner, as `camera` sees them, trimmed as `trim` says,
/// which is planned again when it no longer holds.
pub(super) fn streets(
    camera: &Camera,
    tiles: &[(World, &Decoded)],
    trim: &mut StreetTrim,
) -> Drawn {
    if tiles.is_empty() {
        return Drawn::default();
    }
    let view = View::of(camera);
    let mut kinds = vec![(Kind::Water, water(&view, tiles))];
    kinds.extend(Kind::LINES.iter().map(|&kind| (kind, lines(&view, tiles, kind, camera.zoom))));
    // The tiles in the trim's order, and where each of the frame's lies in it.
    let mut corners: Vec<World> = tiles.iter().map(|&(corner, _)| corner).collect();
    corners.sort_by_key(|corner| (corner.y, corner.x));
    if !trim.holds(camera, &corners) {
        let at = |t: usize| corners.iter().position(|&corner| corner == tiles[t].0).unwrap_or(0);
        let mut always = 0;
        let mut items = vec![[0; TIERS]; corners.len()];
        for (kind, pieces) in &kinds {
            for (t, count) in pieces.by_tile(tiles.len()).into_iter().enumerate() {
                match tier(*kind) {
                    Some(tier) => items[at(t)][usize::from(tier)] += count,
                    None => always += count,
                }
            }
        }
        *trim = StreetTrim::plan(camera, &corners, always, &items);
    }
    let mut drawn = kinds.into_iter().map(|(kind, pieces)| {
        // A tile keeps a kind when it leaves out fewer tiers than the kind's.
        pieces.kept(|t| tier(kind).is_none_or(|tier| tier >= trim.dropped(tiles[t].0)))
    });
    let water = drawn.next().unwrap_or_default();
    Drawn { water, lines: drawn.flatten().collect() }
}

/// The camera's transform from a tile's points to sixteenths of a screen pixel.
struct View {
    center: World,
    shift: u32,
    /// A tile's side, in [`World`] pixels.
    side: i64,
}

impl View {
    fn of(camera: &Camera) -> Self {
        let shift = u32::from(REF_ZOOM.saturating_sub(camera.zoom)).saturating_sub(SUB);
        Self { center: camera.center, shift, side: WORLD_WIDTH >> street_zoom(camera.zoom) }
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

/// The water in `tiles`, as 1-px-tall spans merged per row within each tile, a piece each. A tile's
/// water is cut to its own square, since a tile's polygons run past its edges into its
/// neighbors', so a span belongs to one tile, which the trim needs.
fn water(view: &View, tiles: &[(World, &Decoded)]) -> Pieces {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let mut mask: Option<Vec<bool>> = None;
    let mut rows: Vec<Vec<i64>> = vec![Vec::new(); h];
    let mut spans = Pieces::default();
    // A sixteenths coordinate as the first pixel whose center lies at or past it, within `n`.
    let first_at = |v: i64, n: usize| ceil_div(v - ONE / 2, ONE).clamp(0, n as i64) as usize;
    for (t, &(origin, decoded)) in tiles.iter().enumerate() {
        let side = i32::try_from(view.side).unwrap_or(i32::MAX);
        let (left, top) = view.at(origin, Point { x: 0, y: 0 });
        let (right, bottom) = view.at(origin, Point { x: side, y: side });
        let (c0, c1) = (first_at(left, w), first_at(right, w));
        let (r0, r1) = (first_at(top, h), first_at(bottom, h));
        let mut filled = false;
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
                    let first = first_at(lo, h).max(r0);
                    let last = first_at(hi, h).min(r1);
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
                    let a = first_at(pair[0], w).max(c0);
                    let b = first_at(pair[1], w).min(c1);
                    if a < b {
                        mask[row * w + a..row * w + b].fill(true);
                        filled = true;
                    }
                }
                xs.clear();
            }
        }
        let Some(mask) = mask.as_mut().filter(|_| filled) else { continue };
        for row in r0..r1 {
            let line = &mut mask[row * w..(row + 1) * w];
            let mut col = c0;
            while col < c1 {
                if !line[col] {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < c1 && line[col] {
                    line[col] = false;
                    col += 1;
                }
                spans.items.push(Item::Fill {
                    x: start as i32,
                    y: row as i32,
                    w: (col - start) as i32,
                    h: 1,
                    color: palette::WATER,
                });
                spans.close(t);
            }
        }
    }
    spans
}

/// The lines of `kind` in `tiles` at `zoom`, clipped to the screen, a piece per line drawn.
fn lines(view: &View, tiles: &[(World, &Decoded)], kind: Kind, zoom: u8) -> Pieces {
    let (width, color) = look(kind, zoom);
    let mut pieces = Pieces::default();
    for (t, &(origin, decoded)) in tiles.iter().enumerate() {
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
                        draw(&mut pieces, (from, last), width, color, t);
                        start = Some(last);
                    }
                    end = Some(at);
                }
                if let (Some(from), Some(to)) = (start, end) {
                    draw(&mut pieces, (from, to), width, color, t);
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

/// The line from `a` to `b`, `width` pixels wide across its run, onto `pieces` as one piece of
/// the frame's tile `tile`.
fn draw(pieces: &mut Pieces, (a, b): Line, width: usize, color: Color, tile: usize) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (ox, oy) = if dx.abs() >= dy.abs() { (0, ONE) } else { (ONE, 0) };
    for &k in ACROSS.iter().take(width) {
        let (ox, oy) = (ox * k, oy * k);
        clipped(&mut pieces.items, (a.0 + ox, a.1 + oy), (b.0 + ox, b.1 + oy), color);
    }
    pieces.close(tile);
}

/// A line's ends, in sixteenths of a pixel.
type Line = ((i64, i64), (i64, i64));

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
