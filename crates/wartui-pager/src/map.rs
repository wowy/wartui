//! The map's camera: where it looks and how close, on Web Mercator with 256-px tiles over the
//! Pager's 480×222 screen. Pure, so a test moves it without a Pager.
//!
//! **A place is an integer**, a [`World`] point: Web Mercator's pixels at zoom [`REF_ZOOM`], where
//! the world is 2³² pixels across and one pixel is under a centimeter. A pan of a third of the
//! screen is then an exact shift at any zoom, the camera compares equal to itself after a round
//! trip, and the screen's state can derive `Eq`.
//!
//! **The zoom is a whole step in [`ZOOMS`]**, which holds every step the map offers in one place,
//! so dropping one after a bench changes one constant. The live map opens at [`LIVE_ZOOM`]. A
//! finished capture's whole trail is fitted at the closest step that holds it, with a margin, or at
//! the farthest when none does.
//!
//! **The trail is projected once** ([`Projected`]), as the follower publishes it, and each frame
//! only shifts and scales integers. The Pager's CPU has no floating-point unit, and a long drive
//! holds tens of thousands of points. A closed segment never changes, so only new ones and the open
//! one are projected again.
//!
//! **The territories' look by zoom sits beside [`ZOOMS`]**, so a bench that changes the steps
//! changes them together. Up to [`OUTLINE_ZOOM`] a cell is a few pixels, and a held cell is a
//! fill alone; a gang's adjacent cells in a row are one run, which looks the same and paints as
//! one item. From [`OUTLINE_ZOOM`] each cell also takes an outline, and from [`GRID_ZOOM`] the
//! unheld cells of a fetched tile take a faint grid. Zoom 10 holds about four times zoom 11's
//! cells on the screen, so it draws fills alone for its item count.
//!
//! **The territories' cap comes from the paint cost** ([`territory_cap`]). The Pager paints about
//! a thousand items in some 50 ms, so the territories may add [`TERRITORY_ITEMS`] to a frame. A
//! read covers the screen padded by half a screen each side, four screens' area, so about a
//! quarter of what it holds is on the screen at once. An outlined cell is five items, a fill and
//! four edges; a fill or a run is one.
//!
//! **The streets' look by zoom sits beside [`ZOOMS`] too.** Their tiles are 512 px, as MapLibre
//! draws them, so a view at zoom z draws tiles of zoom z − 1 ([`street_zoom`]), and the phone's
//! style, written for those tiles, reads its zoom one lower than the view's. Motorways, trunk and
//! primary roads draw at every step; secondary roads from [`SECONDARY_ZOOM`], tertiary from
//! [`TERTIARY_ZOOM`], rail from [`RAIL_ZOOM`] and minor roads from [`MINOR_ZOOM`]. The steps out to
//! zoom 10 hold each road four or sixteen times over on the screen, so they keep to the larger
//! classes for the item count, as [`STREET_ITEMS`] caps what a frame draws. At the closest steps a
//! road is a street's real width or less, so roads widen there ([`WIDE_ROAD_ZOOM`],
//! [`WIDE_MINOR_ZOOM`]), and a cell fills most of the screen, so its fill dims
//! ([`fill_percent`]) for the roads over it to read.
//!
//! **Following** keeps the camera on what A asked for: the position on the live map, the whole
//! trail on a finished one. A pan turns it off. A zoom keeps the center, and turns off only a
//! finished capture's fit, which would otherwise undo it.

use std::ops::RangeInclusive;

use wartui_core::trail::{Heat, TrailPoint, TrailSegment};

use crate::screen::{HEIGHT, WIDTH};

/// Every zoom the map offers, farthest first.
pub const ZOOMS: RangeInclusive<u8> = 9..=14;

/// The zoom the live map opens at.
pub const LIVE_ZOOM: u8 = 12;

/// The farthest zoom at which a held territory cell is outlined, and read alone: further out,
/// cells are fills alone, and a gang's adjacent cells in a row are read as one run.
pub const OUTLINE_ZOOM: u8 = 11;

/// The farthest zoom at which the unheld cells of a fetched tile take a grid.
pub const GRID_ZOOM: u8 = 11;

/// The most items the territories may add to a frame, beside the trail and the plates.
pub const TERRITORY_ITEMS: usize = 800;

/// The farthest zoom that draws secondary roads.
pub const SECONDARY_ZOOM: u8 = 10;

/// The farthest zoom that draws tertiary roads.
pub const TERTIARY_ZOOM: u8 = 11;

/// The farthest zoom that draws rail: the phone's style's zoom 10.
pub const RAIL_ZOOM: u8 = 11;

/// The farthest zoom that draws minor roads, service roads and tracks: the phone's style's zoom 12.
pub const MINOR_ZOOM: u8 = 13;

/// The farthest zoom at which motorways and major roads are 3 px wide; further out, 2 px.
pub const WIDE_ROAD_ZOOM: u8 = 13;

/// The farthest zoom at which minor roads, service roads and tracks are 2 px wide; further out,
/// 1 px.
pub const WIDE_MINOR_ZOOM: u8 = 14;

/// The most items the streets may add to a frame. Past it, a frame leaves out the least important
/// kinds toward the screen's edges, minor roads first, so a dense view still paints in time. The
/// paint thread logs each frame's items and time at `debug`, from which a bench sets it.
pub const STREET_ITEMS: usize = 3_000;

/// How much farther from the screen's center each less important tier of streets waits for
/// [`STREET_ITEMS`], in screen pixels: secondary and tertiary roads and water first, then rail and
/// waterways, then minor roads.
pub const TIER_PX: i64 = 32;

/// A held cell's fill, in hundredths of its gang's brightness, out from [`DIM_FILL_ZOOM`].
pub const FILL_PERCENT: u32 = 50;

/// The farthest zoom whose fills are dimmed further, to [`DIM_FILL_PERCENT`]: a cell fills most of
/// the screen there, and the roads over it need the contrast.
pub const DIM_FILL_ZOOM: u8 = 13;

/// A held cell's fill from [`DIM_FILL_ZOOM`], in hundredths of its gang's brightness.
pub const DIM_FILL_PERCENT: u32 = 35;

/// A held cell's fill at `zoom`, in hundredths of its gang's brightness.
#[must_use]
pub const fn fill_percent(zoom: u8) -> u32 {
    if zoom >= DIM_FILL_ZOOM { DIM_FILL_PERCENT } else { FILL_PERCENT }
}

/// The zoom of the street tiles a view at `zoom` draws: 512-px tiles, one zoom below.
#[must_use]
pub const fn street_zoom(zoom: u8) -> u8 {
    zoom.saturating_sub(1)
}

/// The screens' area one territory read covers: the screen padded by half a screen each side.
const READ_SCREENS: usize = 4;

/// Whether territory cells are outlined, and read one by one, at `zoom`.
#[must_use]
pub const fn outlines(zoom: u8) -> bool {
    zoom >= OUTLINE_ZOOM
}

/// Whether the unheld cells of a fetched tile take a grid at `zoom`.
#[must_use]
pub const fn grids(zoom: u8) -> bool {
    zoom >= GRID_ZOOM
}

/// The most cells one territory read at `zoom` holds before it is refused: [`TERRITORY_ITEMS`] on
/// the screen, at five items an outlined cell and one a fill or a run, over a read of
/// [`READ_SCREENS`] screens.
#[must_use]
pub const fn territory_cap(zoom: u8) -> usize {
    let per_cell = if outlines(zoom) { 5 } else { 1 };
    TERRITORY_ITEMS * READ_SCREENS / per_cell
}

/// The zoom [`World`] points are stored at: 256 · 2²⁴ = 2³² pixels around the world.
pub const REF_ZOOM: u8 = 24;

/// The world's width in [`World`] pixels.
const WORLD: f64 = 4_294_967_296.0;

/// The world's width in [`World`] pixels, as an integer.
pub const WORLD_WIDTH: i64 = 1 << 32;

/// The farthest latitude Web Mercator draws, north or south.
const MAX_LAT: f64 = 85.051_128_78;

/// Meters per pixel at the equator at zoom 0, on 256-px tiles.
const M_PER_PX_Z0: f64 = 156_543.033_928;

/// The room a fitted trail leaves at each edge, in pixels.
const FIT_MARGIN: i64 = 16;

/// A place on Web Mercator, in pixels at [`REF_ZOOM`]: `x` east from 180° W, `y` south from the
/// top of the map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct World {
    /// Pixels east.
    pub x: i64,
    /// Pixels south.
    pub y: i64,
}

impl World {
    /// The pixel `point` falls in. Latitudes past Mercator's edge are taken to it.
    #[must_use]
    pub fn of(point: TrailPoint) -> Self {
        let (x, y) = world(point);
        Self { x: x.round() as i64, y: y.round() as i64 }
    }

    /// The place this pixel names, in degrees.
    #[must_use]
    pub fn point(self) -> TrailPoint {
        let lon = self.x as f64 / WORLD * 360.0 - 180.0;
        let n = std::f64::consts::PI * (1.0 - 2.0 * self.y as f64 / WORLD);
        TrailPoint { lat: n.sinh().atan().to_degrees(), lon }
    }
}

/// `point` in [`World`] pixels, unrounded.
fn world(point: TrailPoint) -> (f64, f64) {
    let x = (point.lon + 180.0) / 360.0 * WORLD;
    let phi = point.lat.clamp(-MAX_LAT, MAX_LAT).to_radians();
    let y = (1.0 - phi.tan().asinh() / std::f64::consts::PI) / 2.0 * WORLD;
    (x, y)
}

/// The box a trail fills, in [`World`] pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    /// The north-west corner.
    pub min: World,
    /// The south-east corner.
    pub max: World,
}

impl Extent {
    /// Whether `other` lies wholly inside this box.
    #[must_use]
    pub const fn holds(self, other: Self) -> bool {
        self.min.x <= other.min.x
            && self.min.y <= other.min.y
            && other.max.x <= self.max.x
            && other.max.y <= self.max.y
    }

    /// The box that holds this one and `at`.
    #[must_use]
    pub fn with(self, at: World) -> Self {
        Self {
            min: World { x: self.min.x.min(at.x), y: self.min.y.min(at.y) },
            max: World { x: self.max.x.max(at.x), y: self.max.y.max(at.y) },
        }
    }
}

/// One trail segment, projected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Its heat, for its color.
    pub heat: Heat,
    /// Its points.
    pub points: Vec<World>,
}

impl Line {
    fn of(segment: &TrailSegment) -> Self {
        Self { heat: segment.heat, points: segment.points.iter().map(|&p| World::of(p)).collect() }
    }

    fn extent(&self) -> Option<Extent> {
        let mut points = self.points.iter().copied();
        let first = points.next()?;
        Some(points.fold(Extent { min: first, max: first }, Extent::with))
    }
}

/// A trail, projected: its closed segments, kept as they close, and its open one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Projected {
    /// The follower's epoch these segments are from.
    epoch: Option<u32>,
    closed: Vec<Line>,
    open: Option<Line>,
    /// The box the closed segments fill.
    closed_extent: Option<Extent>,
}

impl Projected {
    /// `closed` and `open`, projected.
    #[must_use]
    pub fn of(closed: &[TrailSegment], open: Option<&TrailSegment>) -> Self {
        let mut projected = Self::default();
        projected.update(0, closed, open);
        projected
    }

    /// Bring this up to the trail of `epoch`: on another epoch, project it whole; on this one, the
    /// segments that closed since and the open one.
    pub fn update(&mut self, epoch: u32, closed: &[TrailSegment], open: Option<&TrailSegment>) {
        if self.epoch != Some(epoch) || closed.len() < self.closed.len() {
            *self = Self { epoch: Some(epoch), ..Self::default() };
        }
        for segment in &closed[self.closed.len()..] {
            let line = Line::of(segment);
            self.closed_extent = match (self.closed_extent, line.extent()) {
                (Some(a), Some(b)) => Some(a.with(b.min).with(b.max)),
                (a, b) => a.or(b),
            };
            self.closed.push(line);
        }
        self.open = open.map(Line::of);
    }

    /// Every segment, in order, the open one last.
    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.closed.iter().chain(&self.open)
    }

    /// The box every point fills, or `None` with no point.
    #[must_use]
    pub fn extent(&self) -> Option<Extent> {
        match (self.closed_extent, self.open.as_ref().and_then(Line::extent)) {
            (Some(a), Some(b)) => Some(a.with(b.min).with(b.max)),
            (a, b) => a.or(b),
        }
    }

    /// The trail's last point: where the drive is now, as far as the trail says.
    #[must_use]
    pub fn last(&self) -> Option<World> {
        self.lines().filter_map(|line| line.points.last()).last().copied()
    }
}

/// Where the map looks, how close, and whether it follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Camera {
    /// The screen's center.
    pub center: World,
    /// A step in [`ZOOMS`].
    pub zoom: u8,
    /// It stays on what A asked for: the position, or a finished capture's whole trail.
    pub following: bool,
}

/// A direction the d-pad pans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pan {
    /// North.
    Up,
    /// South.
    Down,
    /// West.
    Left,
    /// East.
    Right,
}

impl Camera {
    /// [`World`] pixels per screen pixel at the camera's zoom.
    #[must_use]
    pub const fn scale(&self) -> i64 {
        1 << (REF_ZOOM - self.zoom)
    }

    /// `at` on screen, in whole pixels, by integer arithmetic alone: (0, 0) is the top left.
    #[must_use]
    pub const fn pixel(&self, at: World) -> (i64, i64) {
        let scale = self.scale();
        (
            (at.x - self.center.x).div_euclid(scale) + WIDTH as i64 / 2,
            (at.y - self.center.y).div_euclid(scale) + HEIGHT as i64 / 2,
        )
    }

    /// The box the screen shows, grown by `pad` halves of the screen at each edge, in [`World`]
    /// pixels.
    #[must_use]
    pub const fn span(&self, pad: i64) -> Extent {
        let scale = self.scale();
        let half_w = WIDTH as i64 * scale / 2 * (1 + pad);
        let half_h = HEIGHT as i64 * scale / 2 * (1 + pad);
        Extent {
            min: World { x: self.center.x - half_w, y: self.center.y - half_h },
            max: World { x: self.center.x + half_w, y: self.center.y + half_h },
        }
    }

    /// `at` on screen, unrounded: (0, 0) is the top left.
    #[must_use]
    pub fn screen(&self, at: World) -> (f64, f64) {
        let scale = self.scale() as f64;
        (
            (at.x - self.center.x) as f64 / scale + f64::from(WIDTH) / 2.0,
            (at.y - self.center.y) as f64 / scale + f64::from(HEIGHT) / 2.0,
        )
    }

    /// The place at screen pixel (`x`, `y`).
    #[must_use]
    pub fn unproject(&self, x: f64, y: f64) -> TrailPoint {
        let scale = self.scale() as f64;
        World {
            x: (self.center.x as f64 + (x - f64::from(WIDTH) / 2.0) * scale).round() as i64,
            y: (self.center.y as f64 + (y - f64::from(HEIGHT) / 2.0) * scale).round() as i64,
        }
        .point()
    }

    /// Meters per screen pixel at the center's latitude.
    #[must_use]
    pub fn m_per_px(&self) -> f64 {
        let lat = self.center.point().lat.to_radians();
        M_PER_PX_Z0 * lat.cos() / f64::from(1u32 << self.zoom)
    }

    /// Move a third of the screen's width or height toward `pan`, and stop following.
    pub fn pan(&mut self, pan: Pan) {
        let (dx, dy) = match pan {
            Pan::Up => (0, -i64::from(HEIGHT / 3)),
            Pan::Down => (0, i64::from(HEIGHT / 3)),
            Pan::Left => (-i64::from(WIDTH / 3), 0),
            Pan::Right => (i64::from(WIDTH / 3), 0),
        };
        let world = WORLD as i64;
        self.center = World {
            x: (self.center.x + dx * self.scale()).rem_euclid(world),
            y: (self.center.y + dy * self.scale()).clamp(0, world - 1),
        };
        self.following = false;
    }

    /// One zoom step closer with `closer`, else one farther, kept in [`ZOOMS`]. The center stays.
    /// Returns whether the zoom moved.
    pub fn step_zoom(&mut self, closer: bool) -> bool {
        let next = if closer { self.zoom.saturating_add(1) } else { self.zoom.saturating_sub(1) };
        let next = next.clamp(*ZOOMS.start(), *ZOOMS.end());
        let moved = next != self.zoom;
        self.zoom = next;
        moved
    }

    /// The camera that holds all of `extent`, centered on it, at the closest zoom that does, or the
    /// farthest when none does. It follows.
    #[must_use]
    pub fn fit(extent: Extent) -> Self {
        let center = World {
            x: extent.min.x + (extent.max.x - extent.min.x) / 2,
            y: extent.min.y + (extent.max.y - extent.min.y) / 2,
        };
        let (w, h) = (extent.max.x - extent.min.x, extent.max.y - extent.min.y);
        let room_w = i64::from(WIDTH) - 2 * FIT_MARGIN;
        let room_h = i64::from(HEIGHT) - 2 * FIT_MARGIN;
        let zoom = ZOOMS
            .rev()
            .find(|&zoom| {
                let scale = 1i64 << (REF_ZOOM - zoom);
                w <= room_w * scale && h <= room_h * scale
            })
            .unwrap_or(*ZOOMS.start());
        Self { center, zoom, following: true }
    }
}
