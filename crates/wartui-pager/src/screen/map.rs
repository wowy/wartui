//! The Map: a capture's trail over black, with the position, a scale bar, the zoom and, only when
//! there is something to say, one line: why it shows nothing, or what A does once the camera has
//! left what it follows.
//!
//! **Cheap to paint.** The Pager paints a frame of about a thousand items in some 50 ms, so the
//! trail skips any step under a pixel, carried across the segments that join, and every line is
//! clipped to the screen here: pagerctl walks
//! each pixel of a line, those off the screen included. A segment is two lines a pixel apart, in
//! its heat's color, as the phone colors it, over a black casing of a line each side, so it reads
//! over white roads and a gang's fill. The whole trail's casing is drawn before any of its color,
//! so one segment's casing never cuts the segment before it.
//!
//! **A trail that stays within a pixel still shows.** A capture taken at a desk, or a car parked,
//! puts every point within a few meters, under a pixel even at the closest zoom, so no step draws
//! a line. A run of joined segments that ends with no line drawn leaves one 2×2 block in its heat's
//! color at its last point: one item per run, not per point.
//!
//! **The position is drawn after the trail**, a small disk on a black one a pixel wider, so the
//! trail's end stays in sight under it and the dot reads on a white road. A finished capture's map marks where the drive ended the same way, in a color
//! of its own ([`palette::END`]); its start needs no mark.
//!
//! **Map on Home draws no trail**, whatever `trail` holds: it runs with no capture, and the trail
//! the loop keeps is the last map's.
//!
//! **Streets and WDGWars territories are drawn under the trail and the position**, in layers,
//! bottom to top: water (`super::streets`), the territories' grid and fills, waterways and roads,
//! then the territories' outlines. pagerctl has no alpha, so a held cell is a solid fill at half its
//! gang's brightness, dimmer at the closest zooms (`map::fill_percent`), which the roads' light
//! grays and the trail's colors stay readable over, and the water under it is hidden. From `map::OUTLINE_ZOOM` each cell takes a 1-px outline in its
//! gang's color at 0.9, over the roads so a cell's edge stays whole, and from `map::GRID_ZOOM` each
//! fetched tile a faint grid, under the fills and the roads, so it shows only around the unheld
//! cells and never cuts a road. The territories come from the overlay's last read at the camera's
//! zoom (`crate::territory`); a tile never fetched draws nothing, not even the grid. Every edge is
//! a 1-px fill, which the canvas clamps, so nothing off the screen is painted. A patch off the
//! screen is skipped before it becomes an item.
//!
//! **Streets carry their attribution**, `© OpenStreetMap`, written `(c)` in the atlas's
//! characters, in the small font above the zoom ticks, whenever anything of them is on the
//! screen: their data's license asks for it.
//!
//! **The bottom line is the territories', or a keep for offline's**, centered between the scale bar
//! and the zoom ticks on a black plate, and only when there is something to say. A keep's line
//! (`crate::ui::UiState::keep_line`) wins: it runs for minutes and says its progress, while the
//! territories' line comes back with the next fetch. The top line keeps its own.

use pagerctl::Color;
use wartui_core::trail::Heat;

use super::streets::StreetTrim;
use super::{Canvas, Frame, HEIGHT, Item, WIDTH, clamped_fill, palette, streets};
use crate::fonts::Fonts;
use crate::map::{Camera, Line, Projected, World, ZOOMS, fill_percent, grids, outlines};
use crate::streets::Streets;
use crate::territory::{Cells, Overlay};
use crate::ui::{MapOf, MapScreen};
use crate::wording;

/// The position's radius, and the end mark's, in pixels.
const HERE_RADIUS: i32 = 3;

/// The longest the scale bar is drawn, in pixels.
const SCALE_MAX_PX: f64 = 100.0;

/// The scale bar's lengths, in meters, shortest first.
const SCALE_M: [u32; 14] =
    [10, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000, 200_000];

/// The Map `map` shows, with `trail` over the `territories` the overlay last read and the
/// `streets` it holds, trimmed afresh if they pass their budget.
#[must_use]
pub fn draw_map(
    map: &MapScreen,
    trail: &Projected,
    territories: &Overlay,
    streets: &Streets,
    fonts: &Fonts,
) -> Frame {
    draw_map_with(map, trail, (territories, streets), (&mut StreetTrim::default(), None), fonts)
}

/// [`draw_map`], with the streets' trim the last frame left in `trim`, which keeps it while the
/// view holds and plans it again when not (`super::streets`), and `keep_line`, a keep for
/// offline's bottom line (`crate::ui::UiState::keep_line`).
#[must_use]
pub fn draw_map_with(
    map: &MapScreen,
    trail: &Projected,
    (territories, streets): (&Overlay, &Streets),
    (trim, keep_line): (&mut StreetTrim, Option<&str>),
    fonts: &Fonts,
) -> Frame {
    let mut canvas = Canvas { fonts, items: Vec::new() };
    items(&mut canvas, map, trail, (territories, streets), trim, keep_line);
    Frame { items: canvas.items }
}

/// The Map's items, onto `canvas`.
pub(super) fn items(
    canvas: &mut Canvas<'_>,
    map: &MapScreen,
    trail: &Projected,
    (territories, streets): (&Overlay, &Streets),
    trim: &mut StreetTrim,
    keep_line: Option<&str>,
) {
    let drawn = streets::streets(&map.camera, &streets.shown(&map.camera), trim);
    let attributed = !drawn.is_empty();
    canvas.items.extend(drawn.water);
    cell_fills(canvas, &map.camera, territories);
    canvas.items.extend(drawn.lines);
    cell_edges(canvas, &map.camera, territories);
    let home = matches!(map.of, MapOf::Home(_));
    let mut drawn = Trail::default();
    let mut run = None;
    for line in trail.lines().filter(|_| !home) {
        run = segment(&mut drawn, map, line, run);
    }
    if let Some(run) = run {
        run.end(&mut drawn);
    }
    canvas.items.extend(drawn.casing);
    canvas.items.extend(drawn.color);
    let mark = match map.of {
        MapOf::Live | MapOf::Home(_) => map.here.map(|here| (here, palette::HERE)),
        MapOf::Saved { .. } => trail.last().map(|end| (end, palette::END)),
    };
    if let Some((at, color)) = mark {
        let (x, y) = map.camera.screen(at);
        let (x, y) = (x.round() as i32, y.round() as i32);
        disk(canvas, x, y, HERE_RADIUS + 1, Color::BLACK);
        disk(canvas, x, y, HERE_RADIUS, color);
    }
    let scale_right = scale_bar(canvas, map);
    let (ticks_left, ticks_top) = zoom_ticks(canvas, map.camera.zoom);
    if attributed {
        attribution(canvas, ticks_top);
    }
    let said = territories.said(&map.camera).map(wording::territory_line);
    if let Some(line) = keep_line.or(said) {
        bottom_line(canvas, line, scale_right, ticks_left);
    }
    if let Some(line) = wording::map_line(map) {
        let w = canvas.fonts.width(line, Fonts::SMALL);
        canvas.fill(0, 0, w + 6, canvas.fonts.line(Fonts::SMALL) + 2, Color::BLACK);
        canvas.text(3, 1, WIDTH, line, palette::TEXT, Fonts::SMALL);
    }
}

/// The color of the grid over a fetched tile's unheld cells.
const GRID: Color = Color::rgb(0x2C, 0x2C, 0x2C);

/// `rgb` with each channel scaled by `percent` hundredths.
fn dimmed(rgb: u32, percent: u32) -> Color {
    let scale = |shift: u32| (((rgb >> shift) & 0xFF) * percent / 100) as u8;
    Color::rgb(scale(16), scale(8), scale(0))
}

/// The territories the overlay read at the camera's zoom, under the roads: the grid, at a zoom
/// that draws it, then each fill.
fn cell_fills(canvas: &mut Canvas<'_>, camera: &Camera, territories: &Overlay) {
    let Some(layer) = territories.layer_at(camera.zoom) else { return };
    let Cells::Shown { patches, tiles } = &layer.cells else { return };
    if grids(camera.zoom) {
        for tile in tiles {
            let Some((left, top, right, bottom)) = on_screen(camera, tile.min, tile.max) else {
                continue;
            };
            for &x in &tile.xs {
                let x = x_of(camera.pixel(World { x, y: tile.min.y }).0);
                if (left..right).contains(&x) {
                    canvas.fill(x, top, 1, bottom - top, GRID);
                }
            }
            for &y in &tile.ys {
                let y = y_of(camera.pixel(World { x: tile.min.x, y }).1);
                if (top..bottom).contains(&y) {
                    canvas.fill(left, y, right - left, 1, GRID);
                }
            }
        }
    }
    let percent = fill_percent(camera.zoom);
    for patch in patches {
        let Some((left, top, right, bottom)) = on_screen(camera, patch.min, patch.max) else {
            continue;
        };
        canvas.fill(left, top, right - left, bottom - top, dimmed(patch.rgb, percent));
    }
}

/// Each held cell's outline, over the roads, at a zoom that draws them.
fn cell_edges(canvas: &mut Canvas<'_>, camera: &Camera, territories: &Overlay) {
    if !outlines(camera.zoom) {
        return;
    }
    let Some(layer) = territories.layer_at(camera.zoom) else { return };
    let Cells::Shown { patches, .. } = &layer.cells else { return };
    for patch in patches {
        if on_screen(camera, patch.min, patch.max).is_none() {
            continue;
        }
        let edge = dimmed(patch.rgb, 90);
        let (x0, y0) = camera.pixel(patch.min);
        let (x1, y1) = camera.pixel(patch.max);
        let (x0, y0, x1, y1) = (x_of(x0), y_of(y0), x_of(x1), y_of(y1));
        canvas.fill(x0, y0, x1 - x0, 1, edge);
        canvas.fill(x0, y1 - 1, x1 - x0, 1, edge);
        canvas.fill(x0, y0 + 1, 1, y1 - y0 - 2, edge);
        canvas.fill(x1 - 1, y0 + 1, 1, y1 - y0 - 2, edge);
    }
}

/// The streets' attribution, right-aligned just above the zoom ticks' plate, whose top is `above`,
/// on a black plate.
fn attribution(canvas: &mut Canvas<'_>, above: i32) {
    let text = wording::ascii(wording::MAP_ATTRIBUTION);
    let h = canvas.fonts.line(Fonts::SMALL);
    let w = canvas.fonts.width(&text, Fonts::SMALL);
    let (x, y) = (WIDTH - 6 - w, above - h);
    canvas.fill(x - 3, y - 1, w + 6, h + 1, Color::BLACK);
    canvas.text(x, y, w + 1, &text, palette::HINT, Fonts::SMALL);
}

/// The box from `min` to `max` on screen, cut to it, as left, top, right and bottom with the right
/// and bottom left out, or `None` when none of it shows.
fn on_screen(camera: &Camera, min: World, max: World) -> Option<(i32, i32, i32, i32)> {
    let (left, top) = camera.pixel(min);
    let (right, bottom) = camera.pixel(max);
    if right <= 0 || bottom <= 0 || left >= i64::from(WIDTH) || top >= i64::from(HEIGHT) {
        return None;
    }
    let (left, top, right, bottom) = (x_of(left), y_of(top), x_of(right), y_of(bottom));
    (right > left && bottom > top).then_some((left.max(0), top.max(0), right, bottom))
}

/// A pixel's column, held a pixel or two past either edge, so an edge off the screen stays off it.
fn x_of(x: i64) -> i32 {
    x.clamp(-2, i64::from(WIDTH) + 2) as i32
}

/// A pixel's row, held a pixel or two past either edge, so an edge off the screen stays off it.
fn y_of(y: i64) -> i32 {
    y.clamp(-2, i64::from(HEIGHT) + 2) as i32
}

/// The bottom `line`, centered between the scale bar's plate, which ends at `from`, and the
/// zoom ticks', which start at `to`, on a black plate.
fn bottom_line(canvas: &mut Canvas<'_>, line: &str, from: i32, to: i32) {
    let (from, to) = (from + 4, to - 4);
    let h = canvas.fonts.line(Fonts::SMALL);
    let w = canvas.fonts.width(line, Fonts::SMALL).min(to - from - 6);
    let x = ((WIDTH - w) / 2).clamp(from + 3, (to - 3 - w).max(from + 3));
    let y = HEIGHT - 4 - h;
    canvas.fill(x - 3, y - 1, w + 6, h + 2, Color::BLACK);
    canvas.text(x, y, w + 1, line, palette::TEXT, Fonts::SMALL);
}

/// The trail's items: its black casing, drawn first, and its heat colors over it.
#[derive(Debug, Default)]
struct Trail {
    casing: Vec<Item>,
    color: Vec<Item>,
}

/// A run of joined segments as drawn so far.
#[derive(Debug, Clone, Copy)]
struct Run {
    /// The last segment's last point, which the next segment starts on when it joins.
    end: World,
    /// Where the last line drawn ended, on screen: steps under a pixel add up from there.
    from: (f64, f64),
    /// The last point, on screen.
    last: (f64, f64),
    /// A line was drawn.
    drew: bool,
    /// The last segment's heat color.
    color: Color,
}

impl Run {
    /// The run is over: with no line drawn, a 2×2 block at its last point shows it, cased as a
    /// line is.
    fn end(self, trail: &mut Trail) {
        if !self.drew {
            let (x, y) = (self.last.0.round() as i32, self.last.1.round() as i32);
            trail.casing.extend(clamped_fill(x - 1, y - 1, 4, 4, Color::BLACK));
            trail.color.extend(clamped_fill(x, y, 2, 2, self.color));
        }
    }
}

/// A trail segment, two pixels wide in its heat's color over a black pixel each side. A segment that starts where `run` ended
/// runs on from it, so steps under a pixel add up across segments, which are each about 100 m.
/// After a break `run` ends and a new one starts. Returns the run as this segment leaves it.
fn segment(trail: &mut Trail, map: &MapScreen, line: &Line, run: Option<Run>) -> Option<Run> {
    let color = palette::HEAT[heat_index(line.heat)];
    let first = *line.points.first()?;
    let mut run = match run {
        Some(run) if run.end == first => Run { color, ..run },
        broken => {
            if let Some(broken) = broken {
                broken.end(trail);
            }
            let at = map.camera.screen(first);
            Run { end: first, from: at, last: at, drew: false, color }
        }
    };
    for &point in &line.points[1..] {
        let at = map.camera.screen(point);
        run.last = at;
        let from = run.from;
        let (dx, dy) = (at.0 - from.0, at.1 - from.1);
        if dx.abs() < 1.0 && dy.abs() < 1.0 {
            continue;
        }
        // Across the line's run: the color at 0 and 1, the casing at −1 and 2.
        let (ox, oy) = if dx.abs() >= dy.abs() { (0.0, 1.0) } else { (1.0, 0.0) };
        let shifted = |k: f64| ((from.0 + ox * k, from.1 + oy * k), (at.0 + ox * k, at.1 + oy * k));
        for k in [-1.0, 2.0] {
            let (a, b) = shifted(k);
            clipped(&mut trail.casing, a, b, Color::BLACK);
        }
        for k in [0.0, 1.0] {
            let (a, b) = shifted(k);
            clipped(&mut trail.color, a, b, color);
        }
        run.from = at;
        run.drew = true;
    }
    run.end = *line.points.last()?;
    Some(run)
}

/// `heat`'s place in [`palette::HEAT`].
const fn heat_index(heat: Heat) -> usize {
    match heat {
        Heat::Zero => 0,
        Heat::Few => 1,
        Heat::Several => 2,
        Heat::Many => 3,
        Heat::Dense => 4,
    }
}

/// The line from `a` to `b` clipped to the screen (Liang–Barsky), or nothing when it misses it.
fn clipped(items: &mut Vec<Item>, a: (f64, f64), b: (f64, f64), color: Color) {
    let (right, bottom) = (f64::from(WIDTH - 1), f64::from(HEIGHT - 1));
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [(-dx, a.0), (dx, right - a.0), (-dy, a.1), (dy, bottom - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    if t0 > t1 {
        return;
    }
    let at = |t: f64| {
        let x = (a.0 + t * dx).round().clamp(0.0, right) as i32;
        let y = (a.1 + t * dy).round().clamp(0.0, bottom) as i32;
        (x, y)
    };
    let ((x0, y0), (x1, y1)) = (at(t0), at(t1));
    items.push(Item::Line { x0, y0, x1, y1, color });
}

/// A filled disk of radius `r` at (`x`, `y`), a row at a time: the position, a finished trail's
/// end, or the black ring under either.
fn disk(canvas: &mut Canvas<'_>, x: i32, y: i32, r: i32, color: Color) {
    for dy in -r..=r {
        let half = f64::from(r * r - dy * dy).sqrt().floor() as i32;
        canvas.fill(x - half, y + dy, 2 * half + 1, 1, color);
    }
}

/// The longest round length under [`SCALE_MAX_PX`], bottom left, on a black plate. Returns where
/// the plate ends.
fn scale_bar(canvas: &mut Canvas<'_>, map: &MapScreen) -> i32 {
    let m_per_px = map.camera.m_per_px();
    let meters = SCALE_M
        .iter()
        .rev()
        .copied()
        .find(|&m| f64::from(m) / m_per_px <= SCALE_MAX_PX)
        .unwrap_or(SCALE_M[0]);
    let px = ((f64::from(meters) / m_per_px).round() as i32).clamp(2, SCALE_MAX_PX as i32);
    let label = wording::scale(meters);
    let line = canvas.fonts.line(Fonts::SMALL);
    let w = px.max(canvas.fonts.width(&label, Fonts::SMALL));
    let (x, base) = (6, HEIGHT - 4);
    canvas.fill(x - 3, base - line - 7, w + 6, line + 8, Color::BLACK);
    canvas.fill(x, base - 2, px, 2, palette::TEXT);
    canvas.fill(x, base - 6, 1, 4, palette::TEXT);
    canvas.fill(x + px - 1, base - 6, 1, 4, palette::TEXT);
    canvas.text(x, base - line - 6, w + 1, &label, palette::TEXT, Fonts::SMALL);
    x + w + 3
}

/// A tick per step in [`ZOOMS`], bottom right, farthest first, each taller than the last, the
/// camera's lit. Returns where the plate starts, and its top.
fn zoom_ticks(canvas: &mut Canvas<'_>, zoom: u8) -> (i32, i32) {
    let steps = ZOOMS.count() as i32;
    let (w, gap, base) = (3, 3, HEIGHT - 4);
    let tallest = 4 + 2 * (steps - 1);
    let left = WIDTH - 6 - steps * (w + gap) + gap;
    canvas.fill(
        left - 3,
        base - tallest - 3,
        steps * (w + gap) - gap + 6,
        tallest + 6,
        Color::BLACK,
    );
    for (i, step) in ZOOMS.enumerate() {
        let i = i as i32;
        let h = 4 + 2 * i;
        let color = if step == zoom { palette::TEXT } else { palette::DIM };
        canvas.fill(left + i * (w + gap), base - h, w, h, color);
    }
    (left - 3, base - tallest - 3)
}
