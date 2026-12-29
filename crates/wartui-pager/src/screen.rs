//! What each screen shows, as a [`Frame`]: plain data, so tests read the words and check the
//! geometry, and only `crate::device` calls pagerctl.
//!
//! **Nothing leaves the screen.** pagerctl does not clip. At the landscape rotation a filled
//! rectangle that crosses the top or bottom edge draws nothing at all, and a glyph's span that
//! leaves the buffer is dropped whole. So every item is placed strictly inside 480×222 here:
//! [`Canvas`] cuts text that would run past the right edge with `...`, drops a line that would run
//! past the bottom, and clamps every rectangle and line.
//!
//! **Text is measured, never guessed**, through the atlas the device draws with (`Fonts::width`
//! and `Fonts::line`), so a cut lands where the glyphs end.
//!
//! **The fleet screen is read at a glance from the driver's seat.** The unique AP count is the
//! biggest thing on it. Node health is a strip of a cell per slot, filled in its node's severity
//! color as the terminal colors a block's border: green for nothing to do, cyan for a notice,
//! yellow for a warning and red for a fault. A cell sits at its slot's place on the carrier, bus A
//! above bus B, so a node is where the operator looks for it, and a slot with no node is a dim
//! outline. Color alone is not the signal: the problem line under the strip counts the nodes that
//! are ok and names each that is not, worst first, in the TUI's words, after a stopped scan or a
//! stalled planner. The figures a glance does not need, the scan and the planner while they run,
//! and the sightings, are on the capture menu.
//!
//! **A capture with no device has no strip.** It has no node to show, and 14 empty outlines would
//! read as nodes gone missing. The Pager's sources take the strip's place, a line each with its
//! count or why it has none, and the scan takes the problem line's. No screen of one mentions a
//! link that is down, a planner or a node.
//!
//! **A capture started without Bluetooth shows no Bluetooth count**, on any screen, and one started
//! with it shows a zero when it has heard nothing. `View::scans_bluetooth` and
//! `CaptureStats::scans_bluetooth` say which, never the scan mode, which reads stopped during a
//! pause and Wi-Fi alone while a source on the Pager has the Bluetooth.
//!
//! **The Summary keeps the count big and never cuts a warning for a figure.** It has the fleet
//! screen's counts, then the warnings, then the figures, the one missed most first: the rows
//! written and dropped, since a dropped row is a loss, the time and the sightings, each source, the
//! file. The warnings are laid out first and the figures take the lines left, the last going first.
//! Warnings that do not fit under the big count take its room, the bands' with it, since they share
//! its rows, and the counts move up into the title line. Why the capture stopped itself is the
//! first warning, so it always shows whole.

use pagerctl::Color;
use wartui_app::capture::CaptureRow;
use wartui_app::settings::form::Form;
use wartui_app::settings::{
    PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen, PagerWifiMode,
};
use wartui_app::view::{
    CaptureStats, HostShown, NodeRow, Planning, RateShown, ReceiverSummary, ScanShown, Severity,
    ShareShown, Totals, View, WifiBandTotals, approx,
};
use wartui_core::source::SourceState;
use wartui_proto::bus::BUSES;

use crate::capture::Summary;
use crate::fonts::Fonts;
use crate::keep::End;
use crate::streets::Streets;
use crate::territory::Overlay;
use crate::ui::{
    ACTIONS, Borrow, CAPTURES_DELETE_BOTH, CAPTURES_DELETE_DBS, CAPTURES_DELETE_EXPORTS,
    CAPTURES_FIRST, Deleting, GRID_COLUMNS, HomeItem, HomeLink, KeepPage, KeptAreasPage, MENU,
    Page, PageStage, PairPage, Screen, SettingsRow, StopConfirm, Tone, UiState, home_items,
    present, settings_rows,
};
use crate::wording;

mod map;
mod streets;

pub use map::{draw_map, draw_map_with};
pub use streets::StreetTrim;

/// The screen's width at the landscape rotation.
pub const WIDTH: i32 = 480;
/// The screen's height at the landscape rotation.
pub const HEIGHT: i32 = 222;

/// The gap kept from every edge.
const MARGIN: i32 = 4;

/// The width of a paragraph's line.
const LINE_W: i32 = WIDTH - 2 * MARGIN - 4;

/// The colors the screens use.
pub mod palette {
    use pagerctl::Color;

    /// Ordinary text.
    pub const TEXT: Color = Color::WHITE;
    /// Hints, and what is not known yet.
    pub const HINT: Color = Color::rgb(0x9A, 0x9A, 0x9A);
    /// An empty slot's outline, and separators.
    pub const DIM: Color = Color::rgb(0x50, 0x50, 0x50);
    /// A cell's label.
    pub const ON_CELL: Color = Color::BLACK;
    /// Wi-Fi band labels beside the unique AP count.
    pub const WIFI_BAND: Color = Color::rgb(0x74, 0xD5, 0xCF);
    /// Nothing to do.
    pub const OK: Color = Color::rgb(0xA4, 0xF0, 0x9C);
    /// Worth knowing, needing nothing.
    pub const NOTICE: Color = Color::rgb(0x22, 0x9E, 0x9E);
    /// A warning, and the fault lines, as the terminal colors them.
    pub const WARNING: Color = Color::rgb(0xFF, 0xDC, 0x00);
    /// Something to fix.
    pub const FAULT: Color = Color::rgb(0xFF, 0x41, 0x36);
    /// A trail segment's color by its heat, `Heat::Zero` first: the phone's dark theme's.
    pub const HEAT: [Color; 5] = [
        Color::rgb(0x6A, 0x17, 0x6E),
        Color::rgb(0xB1, 0x32, 0x5A),
        Color::rgb(0xE8, 0x64, 0x2A),
        Color::rgb(0xFB, 0xB3, 0x2F),
        Color::rgb(0xFC, 0xFF, 0xA4),
    ];
    /// The position on the map.
    pub const HERE: Color = WARNING;
    /// Where a finished capture's trail ends, on its map.
    pub const END: Color = Color::rgb(0x4D, 0xD0, 0xE1);
    /// Water on the map: a deep, grayed blue, brighter than the phone's so it reads on black, and
    /// darker and duller than a gang's fill at half brightness.
    pub const WATER: Color = Color::rgb(0x12, 0x2A, 0x40);
    /// A river or a stream on the map, brighter than water, so a 1-px line reads.
    pub const WATERWAY: Color = Color::rgb(0x34, 0x6A, 0x9C);
    /// A motorway on the map: white, which reads over a gang's fill.
    pub const MOTORWAY: Color = Color::WHITE;
    /// A trunk, primary, secondary or tertiary road on the map.
    pub const MAJOR_ROAD: Color = Color::rgb(0xE0, 0xE0, 0xE0);
    /// A minor road, a service road or a track on the map.
    pub const MINOR_ROAD: Color = Color::rgb(0xB8, 0xB8, 0xB8);
    /// A railway on the map.
    pub const RAIL: Color = Color::rgb(0x90, 0x90, 0x90);
}

/// The fill of `w` by `h` at (`x`, `y`) cut to the screen, or `None` when none of it shows.
fn clamped_fill(x: i32, y: i32, w: i32, h: i32, color: Color) -> Option<Item> {
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + w).min(WIDTH), (y + h).min(HEIGHT));
    (x1 > x0 && y1 > y0).then_some(Item::Fill { x: x0, y: y0, w: x1 - x0, h: y1 - y0, color })
}

/// One screen's worth of drawing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// What to draw, in order, over a black screen.
    pub items: Vec<Item>,
}

/// One thing to draw.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A line of text whose box's top left is (`x`, `y`). `w` and `h` are its measured advance and
    /// line height.
    Text {
        /// Left edge.
        x: i32,
        /// Top edge.
        y: i32,
        /// Measured width.
        w: i32,
        /// Line height.
        h: i32,
        /// The text, in the atlas's characters only.
        text: String,
        /// Its color.
        color: Color,
        /// Its size, one of `Fonts`' constants.
        size: u8,
    },
    /// A filled rectangle.
    Fill {
        /// Left edge.
        x: i32,
        /// Top edge.
        y: i32,
        /// Width.
        w: i32,
        /// Height.
        h: i32,
        /// Its color.
        color: Color,
    },
    /// A line, both ends included.
    Line {
        /// Start, across.
        x0: i32,
        /// Start, down.
        y0: i32,
        /// End, across.
        x1: i32,
        /// End, down.
        y1: i32,
        /// Its color.
        color: Color,
    },
}

/// The screen `ui` has up, drawn from `view`. Home, the pairing and the Bluetooth adapter's
/// screens, Connecting, Refused, the confirms, both Stopping screens and Summary need no view;
/// another capture screen without one says the capture is starting.
#[must_use]
pub fn draw(ui: &UiState, view: Option<&View>, fonts: &Fonts) -> Frame {
    let mut canvas = Canvas { fonts, items: Vec::new() };
    let said = ui.notice_in(view.map(|view| view.now_ms));
    let notice = said.map(|(text, _)| text);
    match (&ui.screen, view) {
        (Screen::Home { cursor }, _) => {
            home(&mut canvas, (*cursor, ui.link, ui.scan_bluetooth), said)
        }
        (Screen::HomeNotice { page, scroll, .. }, _) => page_screen(&mut canvas, page, *scroll, ""),
        (Screen::Connecting, _) => connecting(&mut canvas, ui.link, notice),
        (Screen::Readying(Borrow::Bluetooth), _) => {
            let (title, body) = (wording::ADAPTER_TITLE, wording::ADAPTER_READYING);
            message(&mut canvas, title, body, palette::TEXT, wording::PAIR_HINT);
        }
        (Screen::Readying(Borrow::Settings), _) => {
            let (title, body) = (wording::SETTINGS_TITLE, wording::SETTINGS_READYING);
            message(&mut canvas, title, body, palette::TEXT, wording::PAIR_HINT);
        }
        (Screen::Returning(Borrow::Bluetooth), _) => {
            let (title, body) = (wording::ADAPTER_TITLE, wording::ADAPTER_RETURNING);
            message(&mut canvas, title, body, palette::TEXT, "");
        }
        (Screen::Returning(Borrow::Settings), _) => {
            let (title, body) = (wording::SETTINGS_TITLE, wording::SETTINGS_RETURNING);
            message(&mut canvas, title, body, palette::TEXT, "");
        }
        (Screen::Pairing(page), _) => pairing(&mut canvas, page),
        // The loop draws the trail with `draw_map`; with none, the map is bare.
        (Screen::Map(shown), view) => {
            let (trail, territories) = (crate::map::Projected::default(), Overlay::new());
            let none = &Streets::new(false);
            let (trim, line) = (&mut StreetTrim::default(), ui.keep_line());
            let layers = (&territories, none);
            map::items(&mut canvas, shown, view, &trail, layers, trim, line.as_deref());
        }
        (Screen::Refused { why }, _) => {
            message(&mut canvas, "Capture not started", why, palette::FAULT, "B home");
        }
        (Screen::Stopping, _) => {
            canvas.text(
                MARGIN,
                MARGIN,
                WIDTH,
                "stopping the capture...",
                palette::HINT,
                Fonts::BODY,
            );
        }
        (Screen::StoppingUpload, _) => {
            canvas.text(
                MARGIN,
                MARGIN,
                WIDTH,
                wording::STOPPING_UPLOAD,
                palette::HINT,
                Fonts::BODY,
            );
        }
        (Screen::Summary(summary), _) => summary_screen(&mut canvas, summary, notice),
        (Screen::ReadingCaptures { .. }, _) => {
            let (title, body) = (wording::CAPTURES_TITLE, wording::CAPTURES_READING);
            message(&mut canvas, title, body, palette::TEXT, wording::CAPTURES_READING_HINT);
        }
        (Screen::PowerCycle { label, .. }, _) => {
            message(
                &mut canvas,
                &format!("power-cycle {label}?"),
                "Its node goes off for a second, then boots again.",
                palette::TEXT,
                "B no  A yes",
            );
            above_hint(&mut canvas, notice, 3);
        }
        (Screen::ConfirmExit { left }, _) => {
            let mut y = canvas.title(wording::EXIT_TITLE) + 4;
            for line in [wording::EXIT_SENDING, wording::EXIT_CUTS_OFF] {
                y = paragraph(&mut canvas, line, y, palette::TEXT);
            }
            if *left > 0 {
                paragraph(&mut canvas, &wording::exit_leaves(*left), y, palette::TEXT);
            }
            canvas.hint(wording::EXIT_HINT);
        }
        (Screen::ConfirmStop, _) => {
            message(
                &mut canvas,
                "Stop the capture?",
                "The last batch is written and the capture file closed.",
                palette::TEXT,
                "B cancel  A stop",
            );
        }
        (Screen::Captures { list, cursor }, _) => {
            captures(&mut canvas, list, *cursor);
            above_hint(&mut canvas, notice, 1);
        }
        (Screen::CaptureActions { list, at, cursor }, _) => {
            let title = list.get(*at).map_or_else(|| "Capture".to_owned(), wording::row_date);
            menu(&mut canvas, &title, &ACTIONS, (*cursor, WIDTH), "B back  A pick");
            above_hint(&mut canvas, notice, 1);
        }
        (Screen::ConfirmDelete { list, what, cursor }, _) => {
            confirm_delete(&mut canvas, list, *what, *cursor);
            above_hint(&mut canvas, notice, 1);
        }
        (Screen::Upload { page, scroll, stop, .. }, _) => match (stop, page.stage) {
            (StopConfirm::Open, PageStage::Sending { left }) => {
                let y = canvas.title(wording::STOP_TITLE) + 4;
                let y = paragraph(&mut canvas, wording::STOP_FINISHES, y, palette::TEXT);
                paragraph(&mut canvas, &wording::stop_leaves(left), y, palette::TEXT);
                canvas.hint(wording::STOP_HINT);
            }
            (StopConfirm::Overtaken, PageStage::Ended) => {
                page_lines(&mut canvas, page, *scroll);
                canvas.hint(wording::BACK_HINT);
            }
            _ => page_screen(&mut canvas, page, *scroll, "B cancel"),
        },
        (Screen::Exported { page, scroll, .. }, _) => {
            page_screen(&mut canvas, page, *scroll, "exporting, please wait");
        }
        // Opened from Home: the Pager's own rows, which need no device.
        (
            Screen::Settings {
                screen,
                territories,
                streets,
                map_refresh,
                saved_streets,
                keep_radius,
                wifi,
                bluetooth,
                form: None,
                cursor,
            },
            _,
        ) => {
            let own = (
                *screen,
                *territories,
                *streets,
                *map_refresh,
                *saved_streets,
                *keep_radius,
                *wifi,
                *bluetooth,
            );
            settings(&mut canvas, own, None, *cursor);
            bottom(&mut canvas, notice, 1);
        }
        (Screen::Licenses { page, scroll, .. }, _) => {
            page_lines(&mut canvas, page, *scroll);
            canvas.hint(wording::LICENSES_HINT);
        }
        (Screen::Keep(page), _) => keep(&mut canvas, ui, page),
        (Screen::KeptAreas(page), _) => {
            kept_areas(&mut canvas, ui, page);
            above_hint(&mut canvas, notice, 1);
        }
        (_, None) => {
            canvas.text(
                MARGIN,
                MARGIN,
                WIDTH,
                "starting the capture...",
                palette::HINT,
                Fonts::BODY,
            );
        }
        (Screen::Fleet { selected }, Some(view)) => {
            fleet(&mut canvas, view, present(*selected, view), notice);
        }
        (Screen::Node { index }, Some(view)) => {
            node(&mut canvas, view, *index);
            bottom(&mut canvas, notice, 3);
        }
        (Screen::Menu { cursor }, Some(view)) => {
            let back = if no_device(view) { "B back" } else { "B back to nodes" };
            menu(&mut canvas, "Capture", &MENU, (*cursor, FIGURES_X - 8), back);
            figures(&mut canvas, view);
            bottom(&mut canvas, notice, 3);
        }
        (Screen::Gps, Some(view)) => {
            gps(&mut canvas, view, ui.rate);
            bottom(&mut canvas, notice, 1);
        }
        (
            Screen::Settings {
                screen,
                territories,
                streets,
                map_refresh,
                saved_streets,
                keep_radius,
                wifi,
                bluetooth,
                form: Some(form),
                cursor,
            },
            Some(view),
        ) => {
            let own = (
                *screen,
                *territories,
                *streets,
                *map_refresh,
                *saved_streets,
                *keep_radius,
                *wifi,
                *bluetooth,
            );
            settings(&mut canvas, own, Some((form, view)), *cursor);
            bottom(&mut canvas, notice, 1);
        }
        (Screen::Faults { scroll }, Some(view)) => {
            faults(&mut canvas, view, *scroll);
            bottom(&mut canvas, notice, 1);
        }
    }
    Frame { items: canvas.items }
}

/// Items placed only inside the screen.
struct Canvas<'a> {
    fonts: &'a Fonts,
    items: Vec<Item>,
}

impl Canvas<'_> {
    /// `text` at (`x`, `y`), cut with `...` to `max_w` and to the screen's right edge, or nothing
    /// when its line would leave the screen. Returns the width drawn.
    fn text(&mut self, x: i32, y: i32, max_w: i32, text: &str, color: Color, size: u8) -> i32 {
        let h = self.fonts.line(size);
        if x < 0 || y < 0 || y + h > HEIGHT {
            return 0;
        }
        let text = fit(self.fonts, &wording::ascii(text), max_w.min(WIDTH - x), size);
        if text.is_empty() {
            return 0;
        }
        let w = self.fonts.width(&text, size);
        self.items.push(Item::Text { x, y, w, h, text, color, size });
        w
    }

    /// A rectangle, clamped to the screen.
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        self.items.extend(clamped_fill(x, y, w, h, color));
    }

    /// A `thick` outline inside the rectangle.
    fn outline(&mut self, x: i32, y: i32, w: i32, h: i32, thick: i32, color: Color) {
        self.fill(x, y, w, thick, color);
        self.fill(x, y + h - thick, w, thick, color);
        self.fill(x, y + thick, thick, h - 2 * thick, color);
        self.fill(x + w - thick, y + thick, thick, h - 2 * thick, color);
    }

    /// A horizontal rule across the screen at `y`.
    fn rule(&mut self, y: i32) {
        let y = y.clamp(0, HEIGHT - 1);
        self.items.push(Item::Line { x0: 0, y0: y, x1: WIDTH - 1, y1: y, color: palette::DIM });
    }

    /// `segments` left to right on one line at `y`, two spaces apart, ending by `right`. The line
    /// ends in `...` when a segment is left out, cut or not: a segment is cut to the room left,
    /// and one that leaves too little for the next to show takes the dots itself.
    fn row(&mut self, y: i32, right: i32, segments: &[(String, Color)], size: u8) {
        let gap = self.fonts.width("  ", size);
        let dots = self.fonts.width("...", size);
        let mut x = MARGIN;
        for (i, (text, color)) in segments.iter().enumerate() {
            let room = right - x;
            let whole = self.fonts.width(&wording::ascii(text), size);
            let crowds = i + 1 < segments.len() && whole + gap + dots > room;
            let text = if crowds { format!("{text} ...") } else { text.clone() };
            let drawn = self.text(x, y, room, &text, *color, size);
            if crowds || drawn < whole {
                break;
            }
            x += drawn + gap;
        }
    }

    /// A hint along the bottom edge. Every hint, here or in a box, names the buttons as the Pager
    /// lays them out: B, then A, then the D-pad. A part for both A and the D-pad goes as A.
    fn hint(&mut self, text: &str) {
        let y = HEIGHT - self.fonts.line(Fonts::SMALL) - 1;
        self.text(MARGIN, y, WIDTH - 2 * MARGIN, text, palette::HINT, Fonts::SMALL);
    }

    /// A screen's title, and the y below it.
    fn title(&mut self, text: &str) -> i32 {
        self.text(MARGIN + 4, MARGIN, WIDTH, text, palette::TEXT, Fonts::TITLE);
        MARGIN + self.fonts.line(Fonts::TITLE) + 4
    }
}

/// `text` cut with `...` to `max_w` at `size`, or as much of `...` as fits.
#[must_use]
pub fn fit(fonts: &Fonts, text: &str, max_w: i32, size: u8) -> String {
    if fonts.width(text, size) <= max_w {
        return text.to_owned();
    }
    let mut kept: Vec<char> = text.chars().collect();
    while kept.pop().is_some() {
        let cut: String = kept.iter().collect::<String>().trim_end().to_owned() + "...";
        if fonts.width(&cut, size) <= max_w {
            return cut;
        }
    }
    let mut dots = String::from("...");
    while !dots.is_empty() && fonts.width(&dots, size) > max_w {
        dots.pop();
    }
    dots
}

/// `text` broken at spaces into lines of at most `max_w` at `size`. Leading spaces indent the
/// first line. A run of spaces inside a line is kept, and one at a break is dropped. A word wider
/// than a line is cut with `...`.
#[must_use]
pub fn wrap(fonts: &Fonts, text: &str, max_w: i32, size: u8) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut gap = 0;
    for word in text.split(' ') {
        if word.is_empty() {
            gap += 1;
            continue;
        }
        let joined = if line.is_empty() {
            let indent = if lines.is_empty() { gap } else { 0 };
            format!("{}{word}", " ".repeat(indent))
        } else {
            format!("{line}{}{word}", " ".repeat(gap + 1))
        };
        gap = 0;
        if fonts.width(&joined, size) <= max_w {
            line = joined;
            continue;
        }
        if line.is_empty() {
            line = fit(fonts, &joined, max_w, size);
            continue;
        }
        lines.push(std::mem::take(&mut line));
        line = fit(fonts, word, max_w, size);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// A page line's color.
#[must_use]
pub const fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::Text => palette::TEXT,
        Tone::Hint => palette::HINT,
        Tone::Ok => palette::OK,
        Tone::Warning => palette::WARNING,
        Tone::Fault => palette::FAULT,
    }
}

/// A source's color: green while it records, yellow while it should and does not or has its 6 GHz
/// off, and a hint's when turned off.
#[must_use]
pub const fn source_color(state: SourceState) -> Color {
    match state {
        SourceState::Running => palette::OK,
        SourceState::SixGhzOff
        | SourceState::Waiting
        | SourceState::Silent
        | SourceState::RadioOff
        | SourceState::Refused
        | SourceState::Absent => palette::WARNING,
        SourceState::Off => palette::HINT,
    }
}

/// A severity's color.
#[must_use]
pub const fn severity_color(severity: Severity) -> Color {
    match severity {
        Severity::Ok => palette::OK,
        Severity::Notice => palette::NOTICE,
        Severity::Warning => palette::WARNING,
        Severity::Fault => palette::FAULT,
    }
}

/// `items` as a menu under `title`, `>` at `cursor`, each cut to end by `right`.
fn menu(
    canvas: &mut Canvas<'_>,
    title: &str,
    items: &[&str],
    (cursor, right): (usize, i32),
    hint: &str,
) {
    let y = canvas.title(title) + 4;
    menu_items(canvas, items, (cursor, right), y);
    canvas.hint(hint);
}

/// `items` from `y` down, `>` at `cursor`, each cut to end by `right`.
fn menu_items(canvas: &mut Canvas<'_>, items: &[&str], (cursor, right): (usize, i32), y: i32) {
    let pitch = canvas.fonts.line(Fonts::BODY) + 6;
    items_at(canvas, items, (cursor, right), y, pitch);
}

/// [`menu_items`], each `pitch` below the one before.
fn items_at(
    canvas: &mut Canvas<'_>,
    items: &[&str],
    (cursor, right): (usize, i32),
    y: i32,
    pitch: i32,
) {
    let mut y = y;
    let indent = canvas.fonts.width("> ", Fonts::BODY);
    for (i, item) in items.iter().enumerate() {
        let x = MARGIN + 8;
        if i == cursor {
            canvas.text(x, y, WIDTH, ">", palette::OK, Fonts::BODY);
            canvas.text(x + indent, y, right - x - indent, item, palette::TEXT, Fonts::BODY);
        } else {
            canvas.text(x + indent, y, right - x - indent, item, palette::HINT, Fonts::BODY);
        }
        y += pitch;
    }
}

/// `totals`' sightings, a line each: Wi-Fi's, then Bluetooth's on a capture that scans `bluetooth`.
fn sightings(totals: &Totals, bluetooth: bool) -> impl Iterator<Item = String> {
    let line = |radio: &str, n: u64| format!("{radio} {} sightings", wording::thousands(n));
    let wifi = line("wifi", totals.wifi_sightings);
    let ble = bluetooth.then(|| line("ble", totals.bluetooth_sightings));
    std::iter::once(wifi).chain(ble)
}

/// Where the capture menu's right-hand column starts.
const FIGURES_X: i32 = WIDTH / 2;

/// The capture menu's right-hand column: the link, the scan, the planner and the sightings, which
/// the fleet screen leaves out to keep its count big, then a row for each source on the Pager, none
/// when only the nodes scan. With no device there is no planner.
fn figures(canvas: &mut Canvas<'_>, view: &View) {
    let small = canvas.fonts.line(Fonts::SMALL);
    let mut rows = vec![
        (wording::link(view), link_color(view)),
        (wording::scan_shown(view), scan_color(view)),
    ];
    if !no_device(view) {
        let planning = view.fleet.planning;
        rows.push((wording::planning(planning), planning_color(planning)));
    }
    rows.extend(sightings(&view.totals, view.scans_bluetooth).map(|text| (text, palette::TEXT)));
    rows.extend(
        view.sources
            .iter()
            .map(|source| (wording::source_line(source), source_color(source.state))),
    );
    let x = FIGURES_X;
    let mut y = MARGIN + canvas.fonts.line(Fonts::TITLE) + 8;
    for (text, color) in &rows {
        canvas.text(x, y, WIDTH - MARGIN - x, text, *color, Fonts::SMALL);
        y += small;
    }
}

/// Home's notice over `link` as a page of its own, when Home's lines do not hold it: titled as
/// Home, its text wrapped to the page's lines in `tone`, for [`UiState::page_notice`]. `None` when
/// the notice fits Home's lines whole.
#[must_use]
pub fn home_notice_page(fonts: &Fonts, link: HomeLink, text: &str, tone: Tone) -> Option<Page> {
    let text = wording::ascii(text);
    // As `lines_up` wraps it on Home.
    if wrap(fonts, &text, WIDTH - 2 * MARGIN, Fonts::SMALL).len() <= home_notice_most(fonts, link) {
        return None;
    }
    let lines = wrap(fonts, &text, LINE_W, Fonts::SMALL).into_iter().map(|line| (line, tone));
    let title = wording::HOME_TITLE.to_owned();
    Some(Page { title, lines: lines.collect(), stage: PageStage::Ended })
}

/// The licenses page for `text`, the payload's licenses file: each of its lines wrapped to the
/// page's lines in [`Tone::Text`], a blank line kept as one, for [`UiState::licenses`]. A rule,
/// a line of `=` or `-` alone, is cut to the page's width without `...`: the file keeps the
/// phone's 72 columns. Wrapped once here, so each frame draws a line as it is.
#[must_use]
pub fn licenses_page(fonts: &Fonts, text: &str) -> Page {
    let mut lines = Vec::new();
    for line in text.lines() {
        if let Some(rule) = fitted_rule(fonts, line) {
            lines.push((rule, Tone::Text));
            continue;
        }
        let wrapped = wrap(fonts, &wording::ascii(line), LINE_W, Fonts::SMALL);
        if wrapped.is_empty() {
            lines.push((String::new(), Tone::Text));
        }
        lines.extend(wrapped.into_iter().map(|line| (line, Tone::Text)));
    }
    let title = wording::LICENSES_TITLE.to_owned();
    Page { title, lines, stage: PageStage::Ended }
}

/// `line` as a rule of as many of its character as fit in [`LINE_W`], when it is one: a run of
/// `=` or `-` alone, less trailing spaces.
fn fitted_rule(fonts: &Fonts, line: &str) -> Option<String> {
    let line = line.trim_end();
    let mark = line.chars().next().filter(|&c| c == '=' || c == '-')?;
    if !line.chars().all(|c| c == mark) {
        return None;
    }
    let mut rule = line.to_owned();
    while fonts.width(&rule, Fonts::SMALL) > LINE_W {
        rule.pop();
    }
    Some(rule)
}

/// The licenses page when the payload's licenses file cannot be read: one fault line, which says
/// to install the payload again. The loop logs why.
#[must_use]
pub fn licenses_unread_page() -> Page {
    let lines = vec![(wording::LICENSES_UNREAD.to_owned(), Tone::Fault)];
    Page { title: wording::LICENSES_TITLE.to_owned(), lines, stage: PageStage::Ended }
}

/// Where Home's items start: below its title.
fn home_top(fonts: &Fonts) -> i32 {
    MARGIN + fonts.line(Fonts::TITLE) + 4 + 4
}

/// The most lines Home's notice takes over `link`: as many as leave every item a pitch of its body
/// line less 4, one at the least and three at the most.
fn home_notice_most(fonts: &Fonts, link: HomeLink) -> usize {
    let (small, body) = (fonts.line(Fonts::SMALL), fonts.line(Fonts::BODY));
    let hint = HEIGHT - small - 1;
    let rows = i32::try_from(home_items(link).len()).unwrap_or(1).max(1);
    let room = (hint - 4 - home_top(fonts) - rows * (body - 4)) / small;
    usize::try_from(room.clamp(1, 3)).unwrap_or(1)
}

/// Home: the menu, and the notice in its tone: why the last capture ended or did not start, or
/// what a save did. The notice takes lines above the hint, as many as [`home_notice_most`] gives,
/// so lines share their leading and never their letters. A longer notice ends in `...`, though the
/// loop puts one up as a page of its own ([`home_notice_page`]). The items close up to leave it.
/// Start shows the scan mode, `bluetooth` adding Bluetooth to WiFi.
fn home(
    canvas: &mut Canvas<'_>,
    (cursor, link, bluetooth): (HomeItem, HomeLink, bool),
    notice: Option<(&str, Tone)>,
) {
    let items = home_items(link);
    let labels: Vec<&str> =
        items.iter().map(|&item| wording::home_item(item, link, bluetooth)).collect();
    let at = items.iter().position(|&item| item == cursor).unwrap_or(0);
    canvas.title(wording::HOME_TITLE);
    let top = home_top(canvas.fonts);
    let small = canvas.fonts.line(Fonts::SMALL);
    let body = canvas.fonts.line(Fonts::BODY);
    let hint = HEIGHT - small - 1;
    let rows = i32::try_from(labels.len()).unwrap_or(1).max(1);
    let mut bottom = hint;
    if let Some((notice, tone)) = notice {
        let most = home_notice_most(canvas.fonts, link);
        let lines = wrap(canvas.fonts, &wording::ascii(notice), LINE_W, Fonts::SMALL).len();
        bottom -= 4 + small * i32::try_from(lines.min(most)).unwrap_or(3);
        lines_up(canvas, notice, hint - 4, most, tone_color(tone));
    }
    let pitch = (body + 6).min((bottom - top) / rows);
    items_at(canvas, &labels, (at, WIDTH), top, pitch);
    canvas.hint(match cursor {
        HomeItem::Link => wording::HOME_LINK_HINT,
        HomeItem::Start => wording::HOME_START_HINT,
        _ => wording::HOME_HINT,
    });
}

/// Pairing: what it did, then how it ended. The latest steps show when they do not all fit.
fn pairing(canvas: &mut Canvas<'_>, page: &PairPage) {
    let top = canvas.title(wording::PAIR_TITLE) + 2;
    let (small, body) = (canvas.fonts.line(Fonts::SMALL), canvas.fonts.line(Fonts::BODY));
    let mut steps = vec![(wording::CONNECTING_BLUETOOTH, Tone::Hint)];
    steps.extend(page.steps.iter().map(|(text, tone)| (text.as_str(), *tone)));
    let mut after: Vec<(String, u8, Color)> = Vec::new();
    if let Some(end) = &page.end {
        let lines = wrap(canvas.fonts, &wording::ascii(&end.text), LINE_W, Fonts::BODY);
        after.extend(lines.into_iter().map(|line| (line, Fonts::BODY, tone_color(end.tone))));
        if end.again.is_some() {
            let lines = wrap(canvas.fonts, wording::PAIR_AGAIN, LINE_W, Fonts::SMALL);
            after.extend(lines.into_iter().map(|line| (line, Fonts::SMALL, palette::TEXT)));
        }
    }
    let height = |size: u8| if size == Fonts::BODY { body } else { small };
    let used: i32 = after.iter().map(|(_, size, _)| height(*size)).sum();
    let bottom = HEIGHT - small - 3;
    let room = usize::try_from((bottom - top - used - 4).max(0) / small).unwrap_or(0);
    let last = steps.len().saturating_sub(1);
    let mut lines: Vec<(String, Color)> = Vec::new();
    for (i, (text, tone)) in steps.iter().enumerate() {
        // The step under way is the one to read.
        let now = i == last && page.end.is_none() && *tone == Tone::Hint;
        let color = if now { palette::TEXT } else { tone_color(*tone) };
        let wrapped = wrap(canvas.fonts, &wording::ascii(text), LINE_W, Fonts::SMALL);
        lines.extend(wrapped.into_iter().map(|line| (line, color)));
    }
    let mut y = top;
    for (line, color) in lines.iter().skip(lines.len().saturating_sub(room)) {
        canvas.text(MARGIN + 4, y, WIDTH, line, *color, Fonts::SMALL);
        y += small;
    }
    y += 4;
    for (line, size, color) in &after {
        if y + height(*size) > bottom {
            break;
        }
        canvas.text(MARGIN + 4, y, WIDTH, line, *color, *size);
        y += height(*size);
    }
    canvas.hint(match &page.end {
        None => wording::PAIR_HINT,
        Some(end) if end.again.is_some() => wording::PAIR_AGAIN_HINT,
        Some(_) => wording::PAIR_ENDED_HINT,
    });
}

/// `text` wrapped in small lines whose last ends at `bottom`, at most `most`, the last cut with
/// `...` when more would follow.
fn lines_up(canvas: &mut Canvas<'_>, text: &str, bottom: i32, most: usize, color: Color) {
    let small = canvas.fonts.line(Fonts::SMALL);
    let room = WIDTH - 2 * MARGIN;
    let mut lines = wrap(canvas.fonts, &wording::ascii(text), room, Fonts::SMALL);
    if lines.len() > most {
        let rest = lines.split_off(most.saturating_sub(1)).join(" ");
        lines.push(fit(canvas.fonts, &format!("{rest} ..."), room, Fonts::SMALL));
    }
    let shown = i32::try_from(lines.len()).unwrap_or(0);
    let mut y = bottom - small * shown;
    for line in &lines {
        canvas.text(MARGIN, y, WIDTH, line, color, Fonts::SMALL);
        y += small;
    }
}

/// The notice while one is up, in up to `most` lines along the bottom of a capture screen, in
/// place of what the screen drew there, its hint included. It takes only the lines it fills, so a
/// one-line notice leaves the capture menu its last items.
fn bottom(canvas: &mut Canvas<'_>, notice: Option<&str>, most: usize) {
    let Some(notice) = notice else { return };
    let small = canvas.fonts.line(Fonts::SMALL);
    let room = WIDTH - 2 * MARGIN;
    let filled = wrap(canvas.fonts, &wording::ascii(notice), room, Fonts::SMALL).len().min(most);
    let top = HEIGHT - small * i32::try_from(filled).unwrap_or(1) - 2;
    canvas.items.retain(|item| match item {
        Item::Text { y, h, .. } => y + h <= top,
        _ => true,
    });
    lines_up(canvas, notice, HEIGHT - 1, most, palette::NOTICE);
}

/// The notice while one is up, in up to `most` lines just above the hint, in place of what the
/// screen drew there. The hint stays, so a confirm's answers always show.
fn above_hint(canvas: &mut Canvas<'_>, notice: Option<&str>, most: usize) {
    let Some(notice) = notice else { return };
    let small = canvas.fonts.line(Fonts::SMALL);
    let hint = HEIGHT - small - 1;
    let top = hint - 4 - small * i32::try_from(most).unwrap_or(1);
    canvas.items.retain(|item| match item {
        Item::Text { y, h, .. } => y + h <= top || *y >= hint,
        _ => true,
    });
    lines_up(canvas, notice, hint - 4, most, palette::NOTICE);
}

/// A screen of one message: `title`, `body` wrapped below it in `color`, and `hint`.
fn message(canvas: &mut Canvas<'_>, title: &str, body: &str, color: Color, hint: &str) {
    let y = canvas.title(title) + 4;
    paragraph(canvas, body, y, color);
    canvas.hint(hint);
}

/// `body` wrapped from `y` down in `color`, as far as the hint leaves room: the y below it.
fn paragraph(canvas: &mut Canvas<'_>, body: &str, y: i32, color: Color) -> i32 {
    let mut y = y;
    let small = canvas.fonts.line(Fonts::SMALL);
    let bottom = HEIGHT - small - 3;
    for line in wrap(canvas.fonts, &wording::ascii(body), WIDTH - 2 * MARGIN - 4, Fonts::BODY) {
        if y + canvas.fonts.line(Fonts::BODY) > bottom {
            break;
        }
        canvas.text(MARGIN + 4, y, WIDTH, &line, color, Fonts::BODY);
        y += canvas.fonts.line(Fonts::BODY);
    }
    y
}

/// A delete's confirm for `what` over `list`. A capture with an export asks which delete, `>` at
/// `cursor`; the deletes of every export say so in the warning's color.
fn confirm_delete(canvas: &mut Canvas<'_>, list: &[CaptureRow], what: Deleting, cursor: usize) {
    let (title, body, color) = match what {
        Deleting::One(at) => {
            let Some(row) = list.get(at) else {
                message(canvas, wording::DELETE_ONE_TITLE, "", palette::TEXT, wording::DELETE_HINT);
                return;
            };
            if !row.exports.is_empty() {
                let y = canvas.title(wording::DELETE_ONE_TITLE) + 4;
                let y = paragraph(canvas, &wording::delete_one(row), y, palette::TEXT);
                menu_items(canvas, &wording::DELETE_ONE_ITEMS, (cursor, WIDTH), y + 6);
                canvas.hint(wording::DELETE_CHOICE_HINT);
                return;
            }
            (wording::DELETE_ONE_TITLE.to_owned(), wording::delete_one(row), palette::TEXT)
        }
        Deleting::Dbs => (
            wording::delete_dbs_title(list.len()),
            wording::DELETE_DBS_BODY.to_owned(),
            palette::TEXT,
        ),
        Deleting::Exports => (
            wording::DELETE_EXPORTS_TITLE.to_owned(),
            wording::ALL_EXPORTS_WARNING.to_owned(),
            palette::WARNING,
        ),
        Deleting::DbsAndExports => (
            wording::delete_both_title(list.len()),
            wording::ALL_EXPORTS_WARNING.to_owned(),
            palette::WARNING,
        ),
    };
    message(canvas, &title, &body, color, wording::DELETE_HINT);
}

/// Connecting: what it looks for over `link`, and the transport's latest reason. A capture with no
/// device never has it up, so it then says nothing of what is looked for.
fn connecting(canvas: &mut Canvas<'_>, link: HomeLink, notice: Option<&str>) {
    let y = canvas.title("Connecting") + 4;
    let looking = match link {
        HomeLink::Usb => wording::CONNECTING,
        HomeLink::Bluetooth => wording::CONNECTING_BLUETOOTH,
        HomeLink::None => "",
    };
    canvas.text(MARGIN + 4, y, WIDTH, looking, palette::TEXT, Fonts::BODY);
    if let Some(notice) = notice {
        let small = canvas.fonts.line(Fonts::SMALL);
        lines_up(canvas, notice, HEIGHT - small - 1 - 4, 5, palette::WARNING);
    }
    canvas.hint("B cancel");
}

/// Summary: what the capture counted, as the fleet screen shows it, anything the operator should
/// know, then its other figures, as many as fit (the module's `//!`). With no stats, a panic's,
/// the figures are the rows and the file alone.
fn summary_screen(canvas: &mut Canvas<'_>, summary: &Summary, notice: Option<&str>) {
    let small = canvas.fonts.line(Fonts::SMALL);
    // The notice takes the line above the hint, and `above_hint` its gap.
    let floor = HEIGHT - small - if notice.is_some() { small + 5 } else { 3 };
    let warnings = summary_warnings(canvas.fonts, summary);
    let warned = small * i32::try_from(warnings.len()).unwrap_or(i32::MAX / small);
    let rule = 2 + small;
    let mut title = vec![(wording::SUMMARY_TITLE.to_owned(), palette::TEXT)];
    let mut y = rule + 3;
    if let Some(stats) = &summary.stats {
        let under = counts_bottom(canvas.fonts, rule) + 3;
        if under + warned <= floor {
            unique_counts(canvas, &stats.totals, stats.scans_bluetooth, rule);
            y = under;
        } else {
            let aps = format!("~{} {UNIQUE_APS}", approx(stats.totals.unique_wifi));
            title.push((aps, palette::TEXT));
            title.extend(stats.scans_bluetooth.then(|| (ble_count(&stats.totals), palette::TEXT)));
        }
    }
    canvas.row(1, WIDTH - MARGIN, &title, Fonts::SMALL);
    canvas.rule(rule);
    for (text, color) in &warnings {
        if y + small > floor {
            break;
        }
        canvas.text(MARGIN, y, WIDTH - 2 * MARGIN, text, *color, Fonts::SMALL);
        y += small;
    }
    // With no counts to draw there is room for the figures at body size.
    let size = if summary.stats.is_some() { Fonts::SMALL } else { Fonts::BODY };
    let line = canvas.fonts.line(size);
    for figures in summary_figures(summary) {
        if y + line > floor {
            break;
        }
        canvas.row(y, WIDTH - MARGIN, &figures, size);
        y += line;
    }
    canvas.hint(wording::SUMMARY_HINT);
    above_hint(canvas, notice, 1);
}

/// The Summary's warnings, wrapped in small lines: why the capture stopped itself, a panic, what
/// may not be back, and each port still held.
fn summary_warnings(fonts: &Fonts, summary: &Summary) -> Vec<(String, Color)> {
    let mut said: Vec<(String, Color)> = Vec::new();
    // First, since the last lines are the ones a full screen leaves out.
    said.extend(summary.reason.map(|reason| (wording::capture_stopped(reason), palette::WARNING)));
    if summary.failed {
        said.push(("the capture may not have saved completely".to_owned(), palette::FAULT));
    }
    said.extend(summary.left.iter().map(|left| (left.clone(), palette::WARNING)));
    said.extend(summary.held.iter().map(|path| (wording::held_port(path), palette::WARNING)));
    said.iter()
        .flat_map(|(text, color)| {
            let lines = wrap(fonts, &wording::ascii(text), WIDTH - 2 * MARGIN, Fonts::SMALL);
            lines.into_iter().map(|line| (line, *color))
        })
        .collect()
}

/// The Summary's figures, a row each, the first the last to go when room runs out (the module's
/// `//!`).
fn summary_figures(summary: &Summary) -> Vec<Vec<(String, Color)>> {
    let dropped = if summary.dropped > 0 { palette::WARNING } else { palette::TEXT };
    let mut rows = vec![vec![
        (format!("written {}", wording::thousands(summary.written)), palette::TEXT),
        (format!("dropped {}", wording::thousands(summary.dropped)), dropped),
    ]];
    if let Some(stats) = &summary.stats {
        let CaptureStats { elapsed_s, totals, scans_bluetooth, .. } = stats;
        let time = format!("time {}", wording::elapsed(*elapsed_s));
        let figures = std::iter::once(time).chain(sightings(totals, *scans_bluetooth));
        rows.push(figures.map(|text| (text, palette::TEXT)).collect());
    }
    rows.extend(summary.stats.iter().flat_map(|stats| &stats.sources).map(|source| {
        let (line, trouble) = wording::source_total(source);
        vec![(line, if trouble { palette::WARNING } else { palette::TEXT })]
    }));
    rows.push(vec![(summary.file.clone(), palette::TEXT)]);
    rows
}

/// Captures: "Upload all new" and the three deletes, then two lines a capture, the cursor's row
/// kept on screen.
fn captures(canvas: &mut Canvas<'_>, list: &[CaptureRow], cursor: usize) {
    let top = canvas.title(wording::CAPTURES_TITLE) + 2;
    let place = format!("{} of {}", cursor + 1, list.len() + CAPTURES_FIRST);
    let w = canvas.fonts.width(&place, Fonts::SMALL);
    canvas.text(WIDTH - MARGIN - w, MARGIN, w, &place, palette::HINT, Fonts::SMALL);
    let (body, small) = (canvas.fonts.line(Fonts::BODY), canvas.fonts.line(Fonts::SMALL));
    let bottom = HEIGHT - small - 3;
    // The rows above the first capture are one line, a capture two.
    let height = |row: usize| if row < CAPTURES_FIRST { body + 4 } else { body + small + 4 };
    // The first row shown is the earliest that still leaves the cursor's whole row on screen.
    let mut first = cursor;
    let mut used = height(cursor);
    while first > 0 && top + used + height(first - 1) <= bottom {
        first -= 1;
        used += height(first);
    }
    let indent = canvas.fonts.width("> ", Fonts::BODY);
    let x = MARGIN + 4;
    let mut y = top;
    for row in first..list.len() + CAPTURES_FIRST {
        if y + height(row) > bottom {
            break;
        }
        let color = if row == cursor { palette::TEXT } else { palette::HINT };
        if row == cursor {
            canvas.text(x, y, WIDTH, ">", palette::OK, Fonts::BODY);
        }
        let (line, detail) = match row.checked_sub(CAPTURES_FIRST).and_then(|i| list.get(i)) {
            Some(capture) => {
                (wording::capture_line(capture), Some(wording::last_uploads(&capture.uploads)))
            }
            None => {
                let label = match row {
                    CAPTURES_DELETE_DBS => wording::DELETE_DBS,
                    CAPTURES_DELETE_EXPORTS => wording::DELETE_EXPORTS,
                    CAPTURES_DELETE_BOTH => wording::DELETE_BOTH,
                    _ => "Upload all new",
                };
                (label.to_owned(), None)
            }
        };
        canvas.text(x + indent, y, WIDTH - MARGIN - x - indent, &line, color, Fonts::BODY);
        if let Some((text, tone)) = detail {
            let room = WIDTH - MARGIN - x - indent;
            canvas.text(x + indent, y + body, room, &text, tone_color(tone), Fonts::SMALL);
        }
        y += height(row);
    }
    if list.is_empty() {
        let at = top + (0..CAPTURES_FIRST).map(height).sum::<i32>();
        canvas.text(x + indent, at, WIDTH, wording::NO_CAPTURES, palette::HINT, Fonts::SMALL);
    }
    canvas.hint("B home  A pick  up/down move");
}

/// A page: its title, then its lines wrapped, from the line `scroll`, and a hint for its stage
/// (`working` while it works).
fn page_screen(canvas: &mut Canvas<'_>, page: &Page, scroll: usize, working: &str) {
    page_lines(canvas, page, scroll);
    canvas.hint(match page.stage {
        PageStage::Working => working,
        PageStage::Confirm => "B cancel  A upload",
        PageStage::Sending { left: 0 } => wording::SENDING_HINT,
        PageStage::Sending { .. } => wording::SENDING_STOP_HINT,
        PageStage::Ended => "B or A back",
    });
}

/// A page's title, then its lines wrapped, from the line `scroll`, with its place when they do
/// not all fit. A blank line takes a line. Only the lines on screen, and the few the fit check
/// reads before it knows they overflow, are wrapped, so a page of thousands draws as fast as a
/// short one.
fn page_lines(canvas: &mut Canvas<'_>, page: &Page, scroll: usize) {
    let top = canvas.title(&page.title);
    let small = canvas.fonts.line(Fonts::SMALL);
    let bottom = HEIGHT - small - 3;
    let scroll = scroll.min(page.lines.len().saturating_sub(1));
    let wrapped = |text: &str| {
        wrap(canvas.fonts, &wording::ascii(text), WIDTH - 2 * MARGIN - 4, Fonts::SMALL)
    };
    // Each line takes its wrapped lines and a gap of 3. The sum stops once past the room.
    let room = (bottom - top).max(0);
    let mut used = 0;
    let fits = page.lines.iter().all(|(text, _)| {
        let lines = i32::try_from(wrapped(text).len().max(1)).unwrap_or(i32::MAX);
        used = lines.saturating_mul(small).saturating_add(3).saturating_add(used);
        used <= room
    });
    // The place is shown only when the lines do not all fit.
    if !fits {
        let place = format!("{} of {}", scroll + 1, page.lines.len());
        let w = canvas.fonts.width(&place, Fonts::SMALL);
        canvas.text(WIDTH - MARGIN - w, MARGIN, w, &place, palette::HINT, Fonts::SMALL);
    }
    let mut y = top;
    'lines: for (text, tone) in page.lines.iter().skip(scroll) {
        let color = tone_color(*tone);
        let lines = wrapped(text);
        if lines.is_empty() {
            if y + small > bottom {
                break;
            }
            y += small;
        }
        for line in lines {
            if y + small > bottom {
                break 'lines;
            }
            // An indent moves the line right, so its item starts where its text does.
            let body = line.trim_start_matches(' ');
            let indent = canvas.fonts.width(&line[..line.len() - body.len()], Fonts::SMALL);
            canvas.text(MARGIN + 4 + indent, y, WIDTH, body, color, Fonts::SMALL);
            y += small;
        }
        y += 3;
    }
}

/// Settings: a row each, the cursor's kept on screen, a locked row saying why. `own` is the Pager's
/// own rows, `screen`, `territories`, `streets`, `map refresh`, `offline radius`, `saved streets`,
/// `Pager Wi-Fi` and `Pager Bluetooth`. `device` is the form and the view now, which the SD rows'
/// locks read, or `None` when opened from Home: then only the Pager's own rows show, and a note
/// says where the device's are.
fn settings(
    canvas: &mut Canvas<'_>,
    (screen, territories, streets, map_refresh, saved_streets, keep_radius, wifi, bluetooth): Own,
    device: Option<(&Form, &View)>,
    cursor: usize,
) {
    let rows = settings_rows(device.is_some());
    let top = canvas.title("Settings") + 2;
    let place = format!("{} of {}", cursor + 1, rows.len());
    let w = canvas.fonts.width(&place, Fonts::SMALL);
    canvas.text(WIDTH - MARGIN - w, MARGIN, w, &place, palette::HINT, Fonts::SMALL);
    let body = canvas.fonts.line(Fonts::BODY);
    let small = canvas.fonts.line(Fonts::SMALL);
    let room = usize::try_from((HEIGHT - small - 3 - top) / body).unwrap_or(1).max(1);
    let first = cursor.saturating_sub(room - 1);
    let indent = canvas.fonts.width("> ", Fonts::BODY);
    let x = MARGIN + 4;
    let value_x = x + indent + canvas.fonts.width("remember device  ", Fonts::BODY);
    let mut y = top;
    for (i, &row) in rows.iter().enumerate().skip(first).take(room) {
        let (label, value) = match row {
            SettingsRow::Screen => {
                (wording::SCREEN_ROW, Ok(wording::pager_screen(screen).to_owned()))
            }
            SettingsRow::Territories => {
                (wording::TERRITORIES_ROW, Ok(wording::territories(territories).to_owned()))
            }
            SettingsRow::Streets => {
                (wording::STREETS_ROW, Ok(wording::streets(streets).to_owned()))
            }
            SettingsRow::MapRefresh => {
                (wording::MAP_REFRESH_ROW, Ok(wording::map_refresh(map_refresh).to_owned()))
            }
            SettingsRow::SavedStreets => {
                (wording::SAVED_STREETS_ROW, Ok(wording::saved_streets(saved_streets).to_owned()))
            }
            SettingsRow::KeepRadius => {
                (wording::KEEP_RADIUS_ROW, Ok(wording::keep_radius(keep_radius).to_owned()))
            }
            SettingsRow::Wifi => (wording::WIFI_ROW, Ok(wording::wifi_mode(wifi).to_owned())),
            SettingsRow::Bluetooth => {
                (wording::BLUETOOTH_ROW, Ok(wording::on_off(bluetooth).to_owned()))
            }
            // A row that opens a page, with no value: its label takes the width.
            SettingsRow::Licenses => {
                if i == cursor {
                    canvas.text(x, y, WIDTH, ">", palette::OK, Fonts::BODY);
                }
                let label = wording::LICENSES_ROW;
                canvas.text(
                    x + indent,
                    y,
                    WIDTH - MARGIN - x - indent,
                    label,
                    palette::TEXT,
                    Fonts::BODY,
                );
                y += body;
                continue;
            }
            SettingsRow::Shared(row) => {
                // Only a screen with a device lists a shared row.
                let Some((form, live)) = device else { continue };
                (
                    wording::row(row),
                    wording::row_value(form, row)
                        .ok_or_else(|| form.lock(row, live).map_or("", wording::lock)),
                )
            }
        };
        if i == cursor {
            canvas.text(x, y, WIDTH, ">", palette::OK, Fonts::BODY);
        }
        canvas.text(x + indent, y, value_x - x - indent, label, palette::TEXT, Fonts::BODY);
        let (value, color) = match value {
            Ok(value) if i == cursor => (format!("< {value} >"), palette::TEXT),
            Ok(value) => (format!("  {value}"), palette::TEXT),
            Err(lock) => (format!("  {lock}"), palette::HINT),
        };
        canvas.text(value_x, y, WIDTH - MARGIN - value_x, &value, color, Fonts::BODY);
        y += body;
    }
    if device.is_none() {
        // The device's rows need a connected device, so they are a capture's. Half a row below
        // the rows, or nearer when that would reach the hint: the seven rows that fit leave it
        // right under the last, its box in the hint's leading.
        let note = wording::DEVICE_SETTINGS_ELSEWHERE;
        let at = (y + body / 2).min(HEIGHT - 2 * small - 2).max(y);
        canvas.text(x, at, LINE_W, note, palette::HINT, Fonts::SMALL);
    }
    canvas.hint(if rows.get(cursor) == Some(&SettingsRow::Licenses) {
        wording::LICENSES_ROW_HINT
    } else {
        "B cancel  A apply  up/down row  left/right change"
    });
}

/// The Pager's own Settings rows: `screen`, `territories`, `streets`, `map refresh`,
/// `offline radius`, `saved streets`, `Pager Wi-Fi` and `Pager Bluetooth`. The tuple holds them in
/// the order the screen names them.
type Own = (
    PagerScreen,
    bool,
    bool,
    PagerMapRefresh,
    PagerSavedStreets,
    PagerKeepRadius,
    PagerWifiMode,
    bool,
);

/// Save for offline: the area, what a keep takes of the streets and the territories, what is kept
/// now, what a keep here does to the areas kept, and a running keep's progress or how the last
/// ended.
fn keep(canvas: &mut Canvas<'_>, ui: &UiState, page: &KeepPage) {
    let mut y = canvas.title(wording::KEEP_TITLE) + 4;
    let body = canvas.fonts.line(Fonts::BODY);
    let radius = ui.pager_keep_radius;
    let size = crate::keep::streets_size(page.center, radius.meters());
    let survey = page.survey.as_ref();
    let due = survey.and_then(|survey| survey.fetch.zip(survey.unkept));
    let lines = [
        wording::keep_area(radius),
        wording::keep_streets(ui.pager_streets, size, due),
        wording::keep_territories(ui.pager_territories, page.survey.as_ref()),
        survey.map_or_else(String::new, |survey| wording::keep_held(&survey.areas)),
    ];
    for line in lines.iter().filter(|line| !line.is_empty()) {
        canvas.text(MARGIN + 4, y, LINE_W, line, palette::TEXT, Fonts::BODY);
        y += body;
    }
    // What a keep here does to the areas, wrapped: the oldest's line takes two.
    if let Some(survey) = survey.filter(|_| ui.keeps_streets(page)) {
        let room = survey.room() || ui.keeping.is_some();
        let color = if room { palette::TEXT } else { palette::WARNING };
        y = paragraph(canvas, &wording::keep_next(survey, page.center), y, color);
    }
    let (said, color) = match (ui.keeping, ui.page_end(page)) {
        (Some(progress), _) => (Some(wording::keep_progress(progress)), palette::OK),
        (None, Some(end @ (End::Kept { .. } | End::Capped { .. }))) => {
            (Some(wording::keep_ended(end)), palette::OK)
        }
        (None, Some(end)) => (Some(wording::keep_ended(end)), palette::NOTICE),
        (None, None) => (None, palette::TEXT),
    };
    if let Some(said) = said {
        // Half a line apart, or less when the areas' line took two: the line still fits.
        let bottom = HEIGHT - canvas.fonts.line(Fonts::SMALL) - 3;
        paragraph(canvas, &said, y + (body / 2).min(bottom - body - y).max(0), color);
    }
    let room = survey.is_some_and(|survey| !ui.keeps_streets(page) || survey.room());
    canvas.hint(match ui.keeping {
        Some(_) => wording::KEEP_CANCEL_HINT,
        // Until the page knows what a keep takes, A starts nothing.
        None if page.survey.is_none() => wording::KEEP_NOTHING_HINT,
        None if ui.keep_done(page) => wording::KEEP_OK_HINT,
        None if ui.keeps_any(page) && room => wording::KEEP_HINT,
        None => wording::KEEP_NOTHING_HINT,
    });
}

/// Saved areas: a row each, newest first, the pick's kept on screen, measured from the Keep page's
/// center; that it reads them, until they are read; or the confirm that asks to remove the pick.
fn kept_areas(canvas: &mut Canvas<'_>, ui: &UiState, page: &KeptAreasPage) {
    let from = page.keep.center;
    let list = page.list.as_deref().unwrap_or_default();
    if page.confirming
        && let Some(area) = list.get(page.cursor)
    {
        let row = wording::area_row(area, from);
        message(canvas, wording::AREA_REMOVE_TITLE, &row, palette::TEXT, wording::AREA_REMOVE_HINT);
        return;
    }
    let top = canvas.title(wording::AREAS_TITLE) + 2;
    if !list.is_empty() {
        let place = format!("{} of {}", page.cursor + 1, list.len());
        let w = canvas.fonts.width(&place, Fonts::SMALL);
        canvas.text(WIDTH - MARGIN - w, MARGIN, w, &place, palette::HINT, Fonts::SMALL);
    }
    let (body, small) = (canvas.fonts.line(Fonts::BODY), canvas.fonts.line(Fonts::SMALL));
    let bottom = HEIGHT - small - 3 - if ui.keeping.is_some() { small + 4 } else { 0 };
    // A row in the body font's height, its text in the small one: the widest is 55 characters.
    let room = usize::try_from((bottom - top) / (body + 2)).unwrap_or(1).max(1);
    let first = page.cursor.saturating_sub(room - 1);
    let indent = canvas.fonts.width("> ", Fonts::BODY);
    let x = MARGIN + 4;
    let mut y = top;
    for (i, area) in list.iter().enumerate().skip(first).take(room) {
        let color = if i == page.cursor { palette::TEXT } else { palette::HINT };
        if i == page.cursor {
            canvas.text(x, y, WIDTH, ">", palette::OK, Fonts::BODY);
        }
        let row = wording::area_row(area, from);
        let at = y + (body - small) / 2;
        canvas.text(x + indent, at, WIDTH - MARGIN - x - indent, &row, color, Fonts::SMALL);
        y += body + 2;
    }
    if list.is_empty() {
        let said = if page.list.is_some() { wording::AREAS_NONE } else { wording::AREAS_READING };
        canvas.text(x + indent, y, WIDTH, said, palette::HINT, Fonts::BODY);
    }
    if ui.keeping.is_some() {
        let at = HEIGHT - small - 1 - 4 - small;
        canvas.text(x, at, WIDTH, wording::AREAS_KEEP_RUNS, palette::HINT, Fonts::SMALL);
    }
    let removable = ui.keeping.is_none() && !list.is_empty();
    canvas.hint(if removable { wording::AREAS_HINT } else { wording::AREAS_BACK_HINT });
}

/// Whether the capture runs on the Pager's own radios alone.
const fn no_device(view: &View) -> bool {
    matches!(view.link.host, HostShown::None)
}

/// The link's color: green while it is up, red while it is down, plain with no device to reach.
const fn link_color(view: &View) -> Color {
    if no_device(view) {
        palette::TEXT
    } else if view.link.up {
        palette::OK
    } else {
        palette::FAULT
    }
}

/// The battery's color: green above 30 %, yellow down to 10 %, red below.
const fn battery_color(pct: u8) -> Color {
    if pct > 30 {
        palette::OK
    } else if pct >= 10 {
        palette::WARNING
    } else {
        palette::FAULT
    }
}

/// A battery icon whose nub ends at `right`, its top at `y`, with the charge inside at `size`, all
/// in [`battery_color`]. The body fits `100%` whatever the charge, so the icon holds still as it
/// moves. Returns the icon's left edge.
fn battery_gauge(canvas: &mut Canvas<'_>, right: i32, y: i32, pct: u8, size: u8) -> i32 {
    const PAD: i32 = 2;
    const NUB_W: i32 = 2;
    let color = battery_color(pct);
    let h = canvas.fonts.line(size);
    let body_w = canvas.fonts.width("100%", size) + 2 * (PAD + 1);
    let body_x = right - NUB_W - body_w;
    canvas.outline(body_x, y, body_w, h, 1, color);
    let nub_h = h / 2;
    canvas.fill(right - NUB_W, y + (h - nub_h) / 2, NUB_W, nub_h, color);
    let text = wording::battery(pct);
    let text_w = canvas.fonts.width(&text, size);
    canvas.text(body_x + (body_w - text_w) / 2, y, text_w, &text, color, size);
    body_x
}

/// The scan's color: dim before the device reports, yellow while nothing or no Bluetooth node
/// scans, or while a capture with no device waits for a fix.
const fn scan_color(view: &View) -> Color {
    if no_device(view) {
        return if view.awaiting_fix { palette::WARNING } else { palette::TEXT };
    }
    match &view.fleet.scan {
        ScanShown::Unknown => palette::HINT,
        ScanShown::Stopped | ScanShown::WifiBluetooth { node: None } => palette::WARNING,
        ScanShown::Wifi | ScanShown::WifiBluetooth { node: Some(_) } => palette::TEXT,
    }
}

/// The planner's color: green while nodes hold shares, yellow while it waits for nodes, red when
/// none it hears can take one.
const fn planning_color(planning: Planning) -> Color {
    match planning {
        Planning::Shares { .. } => palette::OK,
        Planning::WaitingForNodes => palette::WARNING,
        Planning::NoDevice => palette::TEXT,
        _ => palette::FAULT,
    }
}

/// The header's left side, ending by `right`: the link in short, the receiver and a missing
/// position. `pos none` is never left out: the receiver's text is cut to leave it room.
fn link_line(fonts: &Fonts, view: &View, right: i32) -> Vec<(String, Color)> {
    const POS_NONE: &str = "pos none";
    let mut segments = vec![(wording::header_link(view), link_color(view))];
    if let Some(receiver) = &view.receiver {
        let color = match receiver.summary {
            ReceiverSummary::Positioning { .. } => palette::OK,
            _ => palette::WARNING,
        };
        let mut summary = wording::receiver_summary(receiver);
        if !view.position.located {
            let width = |text: &str| fonts.width(text, Fonts::SMALL);
            let others = width(&segments[0].0) + 2 * width("  ") + width(POS_NONE);
            let room = right - MARGIN - others;
            summary = fit(fonts, &wording::ascii(&summary), room, Fonts::SMALL);
        }
        segments.push((summary, color));
    }
    if !view.position.located {
        segments.push((POS_NONE.to_owned(), palette::FAULT));
    }
    segments
}

/// The problem line: a stopped scan and a stalled planner, then how many nodes are ok, then each
/// that is not, worst first and then by slot. With no node, what the planner is waiting for, and
/// with no device, the scan.
fn problem_line(view: &View) -> Vec<(String, Color)> {
    if no_device(view) {
        return vec![(wording::scan_shown(view), scan_color(view))];
    }
    let planning = view.fleet.planning;
    if view.nodes.is_empty() {
        return vec![(wording::planning(planning), planning_color(planning))];
    }
    let mut segments = Vec::new();
    let scan = &view.fleet.scan;
    if matches!(scan, ScanShown::Stopped | ScanShown::WifiBluetooth { node: None }) {
        segments.push((wording::scan(scan), scan_color(view)));
    }
    if !matches!(planning, Planning::Shares { .. }) {
        segments.push((wording::planning(planning), planning_color(planning)));
    }
    let rank = |severity: Severity| match severity {
        Severity::Fault => 0,
        Severity::Warning => 1,
        Severity::Notice => 2,
        Severity::Ok => 3,
    };
    let mut problems: Vec<&NodeRow> =
        view.nodes.iter().filter(|node| node.severity != Severity::Ok).collect();
    problems.sort_by_key(|node| (rank(node.severity), node.slot.index));
    let ok = view.nodes.len() - problems.len();
    if ok > 0 {
        segments.push((format!("{ok} ok"), palette::OK));
    }
    segments.extend(problems.iter().map(|node| {
        (format!("{} {}", node.name(), wording::status(node.status)), severity_color(node.severity))
    }));
    segments
}

/// The cells' pitch across, a cell and the gap after it.
const CELL_PITCH: i32 = 68;
/// A cell's height.
const CELL_H: i32 = 28;
/// The gap between the strip's two rows.
const CELL_GAP: i32 = 3;
/// How thick the selected cell's outline is.
const SELECTED_OUTLINE: i32 = 2;

/// Where the big count's line starts, from the header's rule. The line's top is blank above the
/// digits, so it starts above the rule and the digits sit just under it.
const COUNTS_DROP: i32 = -8;
/// Where `unique APs` starts, from the big count's line, level with the digits' tops.
const APS_DROP: i32 = 16;
/// Where the Bluetooth count starts, from the big count's line, so their baselines meet.
const BLE_DROP: i32 = 44;
/// Where the strip starts, from the end of the big count's line, which is blank below the digits.
const STRIP_DROP: i32 = -9;

/// Where the big counts drawn under the header's `rule` end.
fn counts_bottom(fonts: &Fonts, rule: i32) -> i32 {
    rule + COUNTS_DROP + fonts.line(Fonts::BIG) + STRIP_DROP
}

/// `totals`' unique AP count, big, under the header's `rule`, the Bluetooth count beside it on a
/// capture that scans `bluetooth`, and the Wi-Fi band estimates at the right edge, all above
/// [`counts_bottom`]. The fleet's and the Summary's.
fn unique_counts(canvas: &mut Canvas<'_>, totals: &Totals, bluetooth: bool, rule: i32) {
    let y = rule + COUNTS_DROP;
    let wifi = format!("~{}", approx(totals.unique_wifi));
    let wifi_w = canvas.text(MARGIN, y, WIDTH - 2 * MARGIN, &wifi, palette::TEXT, Fonts::BIG);
    let label_x = MARGIN + wifi_w + canvas.fonts.width("  ", Fonts::SMALL);
    let room = WIDTH - MARGIN - label_x;
    canvas.text(label_x, y + APS_DROP, room, UNIQUE_APS, palette::HINT, Fonts::SMALL);
    if bluetooth {
        let ble = ble_count(totals);
        canvas.text(label_x, y + BLE_DROP, room, &ble, palette::TEXT, Fonts::TITLE);
    }
    band_stack(canvas, &totals.wifi_by_band, counts_bottom(canvas.fonts, rule));
}

/// The unique AP count's label.
const UNIQUE_APS: &str = "unique APs";

/// The unique Bluetooth count: `~637 BLE`.
fn ble_count(totals: &Totals) -> String {
    format!("~{} BLE", approx(totals.unique_bluetooth))
}

/// The fleet: a header line, the link line on the left and the host's temperature and battery on
/// the right; the unique counts ([`unique_counts`]); a strip of a cell per slot, or with no device
/// the Pager's sources; the problem line;
/// and the notice, or else the most urgent fault, or else the first note. While the scan waits for a
/// fix, a box under the header says so. A host reading that is not known draws nothing.
fn fleet(canvas: &mut Canvas<'_>, view: &View, selected: Option<u8>, notice: Option<&str>) {
    let (small, body) = (canvas.fonts.line(Fonts::SMALL), canvas.fonts.line(Fonts::BODY));

    // Right to left: the battery, the temperature, then the link line in what is left.
    let gap = canvas.fonts.width("  ", Fonts::SMALL);
    let mut right = WIDTH - MARGIN;
    if let Some(pct) = view.host.battery_pct {
        right = battery_gauge(canvas, right, 1, pct, Fonts::SMALL) - gap;
    }
    if let Some(mc) = view.host.temp_mc {
        let temp = wording::host_temp(mc);
        let temp_w = canvas.fonts.width(&temp, Fonts::SMALL);
        right -= temp_w;
        canvas.text(right, 1, temp_w, &temp, palette::TEXT, Fonts::SMALL);
        right -= gap;
    }
    canvas.row(1, right, &link_line(canvas.fonts, view, right), Fonts::SMALL);
    let rule = 2 + small;
    canvas.rule(rule);

    let strip = counts_bottom(canvas.fonts, rule);
    unique_counts(canvas, &view.totals, view.scans_bluetooth, rule);
    if no_device(view) {
        source_rows(canvas, view, strip);
    } else {
        node_cells(canvas, view, selected, strip);
    }
    let problems = strip + i32::from(BUSES) * (CELL_H + CELL_GAP);
    canvas.row(problems, WIDTH - MARGIN, &problem_line(view), Fonts::SMALL);

    if view.awaiting_fix {
        // Over the counts and the whole strip, clear of the problem line.
        fix_wait(canvas, view, rule + 3, problems - 2);
    }

    // Fixed for the fault's size, so nothing moves when one appears.
    canvas.rule(HEIGHT - body - 3);
    match notice {
        Some(notice) => {
            let y = HEIGHT - small - 1;
            canvas.text(MARGIN, y, WIDTH - 2 * MARGIN, notice, palette::NOTICE, Fonts::SMALL);
        }
        None => footer_line(canvas, view),
    }
}

/// The strip from `y` down: a cell per slot, in its node's color, or an outline with no node.
fn node_cells(canvas: &mut Canvas<'_>, view: &View, selected: Option<u8>, y: i32) {
    let left = (WIDTH - CELL_PITCH * i32::from(GRID_COLUMNS)) / 2;
    for slot in 0..BUSES * GRID_COLUMNS {
        let (row, col) = (i32::from(slot / GRID_COLUMNS), i32::from(slot % GRID_COLUMNS));
        let (x, y) = (left + col * CELL_PITCH, y + row * (CELL_H + CELL_GAP));
        let (w, h) = (CELL_PITCH - 2, CELL_H);
        match view.nodes.iter().find(|node| node.slot.index == slot) {
            Some(node) => cell(canvas, node, (x, y, w, h), selected == Some(slot)),
            None => canvas.outline(x, y, w, h, 1, palette::DIM),
        }
    }
}

/// The Pager's sources in the strip's place from `y` down, one to each of its rows: Wi-Fi and
/// Bluetooth are all the Pager has.
fn source_rows(canvas: &mut Canvas<'_>, view: &View, y: i32) {
    let drop = (CELL_H - canvas.fonts.line(Fonts::BODY)) / 2;
    for (row, source) in (0..i32::from(BUSES)).zip(&view.sources) {
        let y = y + row * (CELL_H + CELL_GAP) + drop;
        let (line, color) = (wording::source_line(source), source_color(source.state));
        canvas.text(MARGIN, y, WIDTH - 2 * MARGIN, &line, color, Fonts::BODY);
    }
}

/// Three measured, right-aligned Wi-Fi band estimates that end at `bottom`. They fill the room
/// right of the Bluetooth count, so the big counts keep their place and size.
fn band_stack(canvas: &mut Canvas<'_>, bands: &WifiBandTotals, bottom: i32) {
    let rows = [
        ("2.4G", format!("~{}", approx(bands.ghz2_4))),
        ("5G", format!("~{}", approx(bands.ghz5))),
        ("6G", format!("~{}", approx(bands.ghz6))),
    ];
    let label_width =
        rows.iter().map(|(label, _)| canvas.fonts.width(label, Fonts::SMALL)).max().unwrap_or(0);
    let count_width =
        rows.iter().map(|(_, count)| canvas.fonts.width(count, Fonts::SMALL)).max().unwrap_or(0);
    let gap = canvas.fonts.width("  ", Fonts::SMALL);
    let count_x = WIDTH - MARGIN - count_width;
    let label_x = count_x - gap - label_width;
    let small = canvas.fonts.line(Fonts::SMALL);
    let row_gap = 2;
    let row_height = small + row_gap;
    let mut y = bottom - 3 * small - 2 * row_gap;
    for (label, count) in &rows {
        canvas.text(label_x, y, label_width, label, palette::WIFI_BAND, Fonts::SMALL);
        let width = canvas.fonts.width(count, Fonts::SMALL);
        canvas.text(count_x + count_width - width, y, width, count, palette::TEXT, Fonts::SMALL);
        y += row_height;
    }
}

/// The box under the header while the scan waits for a GPS fix, from `y` down to `bottom`, its
/// lines laid out from the top.
fn fix_wait(canvas: &mut Canvas<'_>, view: &View, y: i32, bottom: i32) {
    // As wide as the strip, so nothing of it or the count shows beside the box.
    let x = (WIDTH - CELL_PITCH * i32::from(GRID_COLUMNS)) / 2;
    let w = WIDTH - 2 * x;
    let inner = w - 16;
    let heading =
        wrap(canvas.fonts, "waiting for a GPS fix before the scan starts", inner, Fonts::BODY);
    let status = format!("gps: {}", wording::receiver_status_on(view.receiver.as_ref()));
    let h = bottom - y;
    canvas.fill(x, y, w, h, Color::BLACK);
    canvas.outline(x, y, w, h, 2, palette::WARNING);
    // Inside the outline, with a pad: a line that would cross it is left out, and those after it.
    let floor = bottom - 2 - 2;
    // Each line's text, color, size and the space above it.
    let mut lines: Vec<(&str, Color, u8, i32)> =
        heading.iter().map(|line| (line.as_str(), palette::WARNING, Fonts::BODY, 0)).collect();
    lines.push((&status, palette::TEXT, Fonts::SMALL, 4));
    lines.push(("B menu  A start without a fix", palette::HINT, Fonts::SMALL, 8));
    let mut line_y = y + 8;
    for (text, color, size, above) in lines {
        line_y += above;
        let h = canvas.fonts.line(size);
        if line_y + h > floor {
            break;
        }
        canvas.text(x + 8, line_y, inner, text, color, size);
        line_y += h;
    }
}

/// One node's cell in the box `(x, y, w, h)`: filled in its severity's color, with its label.
fn cell(
    canvas: &mut Canvas<'_>,
    node: &NodeRow,
    (x, y, w, h): (i32, i32, i32, i32),
    selected: bool,
) {
    canvas.fill(x, y, w, h, severity_color(node.severity));
    if selected {
        canvas.outline(x, y, w, h, SELECTED_OUTLINE, palette::TEXT);
    }
    let label_y = y + (h - canvas.fonts.line(Fonts::BODY)) / 2;
    let inner = w - 2 * CELL_PAD;
    canvas.text(x + CELL_PAD, label_y, inner, node.name(), palette::ON_CELL, Fonts::BODY);
}

/// The space between a cell's edge and its label.
const CELL_PAD: i32 = 4;

/// The footer: the most urgent fault at body size, or else the first note, and how many more the
/// faults screen lists. Both end at the screen's bottom edge.
fn footer_line(canvas: &mut Canvas<'_>, view: &View) {
    let (text, color, size) = match (view.faults.first(), view.notes.first()) {
        (Some(fault), _) => (wording::fault(fault), palette::WARNING, Fonts::BODY),
        (None, Some(note)) => (wording::note(note), palette::TEXT, Fonts::SMALL),
        (None, None) => return,
    };
    let small_y = HEIGHT - canvas.fonts.line(Fonts::SMALL) - 1;
    let more = view.faults.len() + view.notes.len() - 1;
    let mut right = WIDTH - MARGIN;
    if more > 0 {
        let count = format!("+{more}");
        let w = canvas.fonts.width(&count, Fonts::SMALL);
        right -= w;
        canvas.text(right, small_y, w, &count, palette::HINT, Fonts::SMALL);
        right -= canvas.fonts.width(" ", Fonts::SMALL);
    }
    let y = HEIGHT - canvas.fonts.line(size) - 1;
    canvas.text(MARGIN, y, right - MARGIN, &text, color, size);
}

/// One node: its label and address, then a row each for its state.
fn node(canvas: &mut Canvas<'_>, view: &View, index: u8) {
    let Some(node) = view.nodes.iter().find(|node| node.slot.index == index) else {
        canvas.title("no node in this slot");
        canvas.hint("B back to nodes");
        return;
    };
    canvas.text(MARGIN + 4, MARGIN, WIDTH, node.name(), palette::TEXT, Fonts::TITLE);
    let name_w = canvas.fonts.width(node.name(), Fonts::TITLE);
    let tail = node.mac_tail.as_deref().unwrap_or(wording::NONE);
    let body = canvas.fonts.line(Fonts::BODY);
    let title = canvas.fonts.line(Fonts::TITLE);
    let x = MARGIN + 4 + name_w + canvas.fonts.width("  ", Fonts::BODY);
    canvas.text(x, MARGIN + title - body, WIDTH, tail, palette::HINT, Fonts::BODY);

    let share_color =
        match &node.share {
            ShareShown::Idle | ShareShown::Unassigned => palette::HINT,
            ShareShown::Channels { pending: true, .. }
            | ShareShown::Bluetooth { pending: true } => palette::WARNING,
            ShareShown::Channels { pending: false, .. }
            | ShareShown::Bluetooth { pending: false } => palette::TEXT,
        };
    let mut health = wording::die_temp(node.die_temp_c);
    if node.hot {
        health.push_str(" hot");
    }
    if node.supply_dropped {
        health.push_str("  supply dropped");
    }
    let warn = |on: bool| if on { palette::WARNING } else { palette::TEXT };
    let firmware_color = warn(node.firmware.as_ref().is_some_and(|f| f.update_to.is_some()));
    let rows = [
        (wording::status(node.status), severity_color(node.severity)),
        (wording::share(&node.share), share_color),
        (format!("sightings {}", wording::thousands(node.sightings)), palette::TEXT),
        (format!("die {health}"), warn(node.hot || node.supply_dropped)),
        (
            format!("batches lost {}", wording::thousands(node.batches_lost)),
            warn(node.batches_lost > 0),
        ),
        (format!("firmware {}", wording::firmware(node.firmware.as_ref())), firmware_color),
    ];
    let mut y = MARGIN + title + 6;
    for (text, color) in &rows {
        canvas.text(MARGIN + 4, y, WIDTH - 2 * MARGIN - 4, text, *color, Fonts::BODY);
        y += body;
    }
    canvas.hint("B back to nodes  A power-cycle  up/down node");
}

/// The receiver: its summary, its fix, its position, where it is read and its rate on the left,
/// its sky on the right.
fn gps(canvas: &mut Canvas<'_>, view: &View, rate: Option<RateShown>) {
    let top = canvas.title("GPS");
    let receiver = view.receiver.as_ref();
    let summary = receiver.map_or_else(|| "gps off".to_owned(), wording::receiver_summary);
    let summary_x = MARGIN
        + 4
        + canvas.fonts.width("GPS", Fonts::TITLE)
        + canvas.fonts.width("  ", Fonts::BODY);
    let body = canvas.fonts.line(Fonts::BODY);
    let title_h = canvas.fonts.line(Fonts::TITLE);
    canvas.text(
        summary_x,
        MARGIN + title_h - body,
        WIDTH - MARGIN - summary_x,
        &summary,
        palette::TEXT,
        Fonts::BODY,
    );

    let sky = receiver.and_then(|r| r.sky.as_ref());
    let value = |v: Option<String>| v.unwrap_or_else(|| wording::NONE.to_owned());
    let rows = [
        wording::receiver_status(receiver),
        sky.map_or_else(
            || format!("sats {}", wording::NONE),
            |s| {
                let used = value(s.used.map(|n| n.to_string()));
                format!("{used} used, {} in view", s.satellites.len())
            },
        ),
        format!("lat {}", value(sky.and_then(|s| s.lat).map(|lat| format!("{lat:.6}")))),
        format!("lon {}", value(sky.and_then(|s| s.lon).map(|lon| format!("{lon:.6}")))),
        format!("alt {}", value(sky.and_then(|s| s.alt_m).map(|alt| format!("{alt:.1} m")))),
        format!("hdop {}", value(sky.and_then(|s| s.hdop).map(|hdop| format!("{hdop:.1}")))),
    ];
    let column = WIDTH / 2;
    let mut y = top + 2;
    for row in &rows {
        canvas.text(MARGIN + 4, y, column - MARGIN - 8, row, palette::TEXT, Fonts::BODY);
        y += body;
    }
    let small = canvas.fonts.line(Fonts::SMALL);
    let port = wording::receiver_port(receiver);
    canvas.text(MARGIN + 4, y, column - MARGIN - 8, &port, palette::TEXT, Fonts::SMALL);
    let rate = wording::receiver_rate(rate);
    canvas.text(MARGIN + 4, y + small, column - MARGIN - 8, &rate, palette::TEXT, Fonts::SMALL);

    let bottom = HEIGHT - small - 3;
    let satellites = sky.map_or(&[][..], |s| &s.satellites);
    let x = column + 4;
    let max_w = WIDTH - MARGIN - x;
    let mut y = top + 2;
    if satellites.is_empty() {
        canvas.text(x, y, max_w, "none in view", palette::HINT, Fonts::SMALL);
    } else {
        canvas.text(x, y, max_w, "sys  PRN  SNR  used", palette::HINT, Fonts::SMALL);
        y += small;
        let room = usize::try_from((bottom - y) / small).unwrap_or(0);
        let shown = if satellites.len() > room { room.saturating_sub(1) } else { satellites.len() };
        for s in &satellites[..shown] {
            let snr = s.snr.map_or_else(|| wording::NONE.to_owned(), |snr| snr.to_string());
            let text = format!(
                "{:<4} {:>4} {:>4}  {}",
                wording::system(s.system),
                s.prn,
                snr,
                if s.used { "yes" } else { "no" }
            );
            let color = if s.used { palette::OK } else { palette::TEXT };
            canvas.text(x, y, max_w, &text, color, Fonts::SMALL);
            y += small;
        }
        if shown < satellites.len() {
            let more = format!("+{} more", satellites.len() - shown);
            canvas.text(x, y, max_w, &more, palette::HINT, Fonts::SMALL);
        }
    }
    canvas.hint("B back to the menu");
}

/// Every fault, most urgent first, then every note, each wrapped, from `scroll` on.
fn faults(canvas: &mut Canvas<'_>, view: &View, scroll: usize) {
    let top = canvas.title("Faults and notes");
    let entries: Vec<(String, Color)> = view
        .faults
        .iter()
        .map(|fault| (wording::fault(fault), palette::WARNING))
        .chain(view.notes.iter().map(|note| (wording::note(note), palette::TEXT)))
        .collect();
    let small = canvas.fonts.line(Fonts::SMALL);
    let bottom = HEIGHT - small - 3;
    if entries.is_empty() {
        canvas.text(MARGIN + 4, top, WIDTH, "no faults or notes", palette::HINT, Fonts::SMALL);
    } else {
        let scroll = scroll.min(entries.len() - 1);
        let place = format!("{} of {}", scroll + 1, entries.len());
        let w = canvas.fonts.width(&place, Fonts::SMALL);
        canvas.text(WIDTH - MARGIN - w, MARGIN, w, &place, palette::HINT, Fonts::SMALL);
        let mut y = top;
        'entries: for (text, color) in &entries[scroll..] {
            for line in wrap(canvas.fonts, text, WIDTH - 2 * MARGIN - 4, Fonts::SMALL) {
                if y + small > bottom {
                    break 'entries;
                }
                canvas.text(MARGIN + 4, y, WIDTH, &line, *color, Fonts::SMALL);
                y += small;
            }
            y += 3;
        }
    }
    canvas.hint("B back to the menu  up/down scroll");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_color_steps_down_when_charge_crosses_thirty_and_ten() {
        assert_eq!(battery_color(31), palette::OK);
        assert_eq!(battery_color(30), palette::WARNING);
        assert_eq!(battery_color(10), palette::WARNING);
        assert_eq!(battery_color(9), palette::FAULT);
    }

    #[test]
    fn fit_cuts_with_dots_when_text_is_wider_than_room() {
        let fonts = Fonts::load().unwrap();
        let cut = fit(
            &fonts,
            "a long line of text",
            fonts.width("a long li...", Fonts::SMALL),
            Fonts::SMALL,
        );
        assert_eq!(cut, "a long li...");
    }

    #[test]
    fn fit_keeps_text_when_it_fits() {
        let fonts = Fonts::load().unwrap();
        assert_eq!(fit(&fonts, "N14", 480, Fonts::BODY), "N14");
    }

    #[test]
    fn wrap_breaks_at_spaces_when_line_is_full() {
        let fonts = Fonts::load().unwrap();
        let room = fonts.width("heartbeat", Fonts::SMALL);
        assert_eq!(wrap(&fonts, "no heartbeat", room, Fonts::SMALL), ["no", "heartbeat"]);
    }

    #[test]
    fn wrap_keeps_leading_spaces_when_first_line_is_indented() {
        let fonts = Fonts::load().unwrap();
        assert_eq!(wrap(&fonts, "  in 3 uploads", 480, Fonts::SMALL), ["  in 3 uploads"]);
        let room = fonts.width("  uploads:", Fonts::SMALL);
        assert_eq!(wrap(&fonts, "  uploads: 3", room, Fonts::SMALL), ["  uploads:", "3"]);
    }

    #[test]
    fn wrap_keeps_double_space_when_it_is_inside_a_line() {
        let fonts = Fonts::load().unwrap();
        assert_eq!(wrap(&fonts, "WDGWars  12 rows", 480, Fonts::SMALL), ["WDGWars  12 rows"]);
        let room = fonts.width("WDGWars", Fonts::SMALL);
        assert_eq!(wrap(&fonts, "WDGWars  12", room, Fonts::SMALL), ["WDGWars", "12"]);
    }
}
