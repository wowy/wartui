//! The Map: a capture's trail over black, with the position, a scale bar, the zoom and, only when
//! there is something to say, one line: why it shows nothing, or what A does once the camera has
//! left what it follows.
//!
//! **Cheap to paint.** The Pager paints a frame of about a thousand items in some 50 ms, so the
//! trail skips any step under a pixel, carried across the segments that join, and every line is
//! clipped to the screen here: pagerctl walks
//! each pixel of a line, those off the screen included. A segment is two lines a pixel apart, in
//! its heat's color, as the phone colors it.
//!
//! **A trail that stays within a pixel still shows.** A capture taken at a desk, or a car parked,
//! puts every point within a few meters, under a pixel even at the closest zoom, so no step draws
//! a line. A run of joined segments that ends with no line drawn leaves one 2×2 block in its heat's
//! color at its last point: one item per run, not per point.
//!
//! **The position is drawn after the trail**, a small disk with no ring, so the trail's end stays
//! in sight under it. A finished capture's map marks where the drive ended the same way, in a color
//! of its own ([`palette::END`]); its start needs no mark.
//!
//! **Map on Home draws no trail**, whatever `trail` holds: it runs with no capture, and the trail
//! the loop keeps is the last map's.

use pagerctl::Color;
use wartui_core::trail::Heat;

use super::{Canvas, Frame, HEIGHT, Item, WIDTH, palette};
use crate::fonts::Fonts;
use crate::map::{Line, Projected, World, ZOOMS};
use crate::ui::{MapOf, MapScreen};
use crate::wording;

/// The position's radius, and the end mark's, in pixels.
const HERE_RADIUS: i32 = 3;

/// The longest the scale bar is drawn, in pixels.
const SCALE_MAX_PX: f64 = 100.0;

/// The scale bar's lengths, in meters, shortest first.
const SCALE_M: [u32; 14] =
    [10, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000, 200_000];

/// The Map `map` shows, with `trail`.
#[must_use]
pub fn draw_map(map: &MapScreen, trail: &Projected, fonts: &Fonts) -> Frame {
    let mut canvas = Canvas { fonts, items: Vec::new() };
    items(&mut canvas, map, trail);
    Frame { items: canvas.items }
}

/// The Map's items, onto `canvas`.
pub(super) fn items(canvas: &mut Canvas<'_>, map: &MapScreen, trail: &Projected) {
    let home = matches!(map.of, MapOf::Home(_));
    let mut run = None;
    for line in trail.lines().filter(|_| !home) {
        run = segment(canvas, map, line, run);
    }
    if let Some(run) = run {
        run.end(canvas);
    }
    let mark = match map.of {
        MapOf::Live | MapOf::Home(_) => map.here.map(|here| (here, palette::HERE)),
        MapOf::Saved { .. } => trail.last().map(|end| (end, palette::END)),
    };
    if let Some((at, color)) = mark {
        let (x, y) = map.camera.screen(at);
        disk(canvas, x.round() as i32, y.round() as i32, color);
    }
    scale_bar(canvas, map);
    zoom_ticks(canvas, map.camera.zoom);
    if let Some(line) = wording::map_line(map) {
        let w = canvas.fonts.width(line, Fonts::SMALL);
        canvas.fill(0, 0, w + 6, canvas.fonts.line(Fonts::SMALL) + 2, Color::BLACK);
        canvas.text(3, 1, WIDTH, line, palette::TEXT, Fonts::SMALL);
    }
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
    /// The run is over: with no line drawn, a 2×2 block at its last point shows it.
    fn end(self, canvas: &mut Canvas<'_>) {
        if !self.drew {
            let (x, y) = (self.last.0.round() as i32, self.last.1.round() as i32);
            canvas.fill(x, y, 2, 2, self.color);
        }
    }
}

/// A trail segment, two pixels wide in its heat's color. A segment that starts where `run` ended
/// runs on from it, so steps under a pixel add up across segments, which are each about 100 m.
/// After a break `run` ends and a new one starts. Returns the run as this segment leaves it.
fn segment(canvas: &mut Canvas<'_>, map: &MapScreen, line: &Line, run: Option<Run>) -> Option<Run> {
    let color = palette::HEAT[heat_index(line.heat)];
    let first = *line.points.first()?;
    let mut run = match run {
        Some(run) if run.end == first => Run { color, ..run },
        broken => {
            if let Some(broken) = broken {
                broken.end(canvas);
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
        clipped(&mut canvas.items, from, at, color);
        // The second pixel, across the line's run.
        let (ox, oy) = if dx.abs() >= dy.abs() { (0.0, 1.0) } else { (1.0, 0.0) };
        clipped(&mut canvas.items, (from.0 + ox, from.1 + oy), (at.0 + ox, at.1 + oy), color);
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

/// The position, or a finished trail's end: a filled disk at (`x`, `y`), a row at a time.
fn disk(canvas: &mut Canvas<'_>, x: i32, y: i32, color: Color) {
    let r = HERE_RADIUS;
    for dy in -r..=r {
        let half = f64::from(r * r - dy * dy).sqrt().floor() as i32;
        canvas.fill(x - half, y + dy, 2 * half + 1, 1, color);
    }
}

/// The longest round length under [`SCALE_MAX_PX`], bottom left, on a black plate.
fn scale_bar(canvas: &mut Canvas<'_>, map: &MapScreen) {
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
}

/// A tick per step in [`ZOOMS`], bottom right, farthest first, each taller than the last, the
/// camera's lit.
fn zoom_ticks(canvas: &mut Canvas<'_>, zoom: u8) {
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
}
