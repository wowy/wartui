//! The unique counts are drawn big at every screen size, because they are what a driver glances
//! at. The wide layout stacks them at the left of the strip; the narrow one puts them side by
//! side above the chart, and stacks them too when both do not fit beside each other. Only a strip
//! too small for one big glyph reduces them to a line of text.
//!
//! A run started without Bluetooth has no Bluetooth count, in any layout, and one started with it
//! shows a zero until it hears something. `View::scans_bluetooth` says which. The scan mode cannot:
//! it reads stopped during a pause, and Wi-Fi alone while a receiver on the host has the Bluetooth.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use tui_big_text::{BigText, PixelSize};
use wartui_app::view::{Totals, View, approx};

use crate::text::thousands;

/// Rows one group takes: one row of Quadrant glyphs.
const GROUP_H: u16 = 4;

/// Columns a Quadrant glyph takes.
const GLYPH_W: u16 = 4;

/// Where the second group starts when the two sit side by side.
const SECOND_AT: u16 = 27;

/// The narrowest the wide layout's counts column is.
const WIDE_W: u16 = 29;

/// Below this width, or below [`GROUP_H`] rows, the counts are one line of text.
const MIN_W: u16 = 24;

/// One kind's count: `~`, the estimate in big glyphs, and two labels beside them.
struct Group {
    digits: String,
    style: Style,
    labels: [String; 2],
}

impl Group {
    /// The Wi-Fi group.
    fn wifi(totals: &Totals) -> Self {
        Self {
            digits: approx(totals.unique_wifi),
            style: Style::new().fg(Color::Green),
            labels: ["unique APs".to_owned(), format!("{} wifi", thousands(totals.wifi_sightings))],
        }
    }

    /// The Bluetooth group.
    fn ble(totals: &Totals) -> Self {
        Self {
            digits: approx(totals.unique_bluetooth),
            style: Style::new().fg(Color::Blue),
            labels: [
                "unique BLE".to_owned(),
                format!("{} bt", thousands(totals.bluetooth_sightings)),
            ],
        }
    }

    /// Where the labels start, from the group's left.
    fn label_at(&self) -> u16 {
        let glyphs = u16::try_from(self.digits.chars().count()).unwrap_or(u16::MAX);
        glyphs.saturating_mul(GLYPH_W).saturating_add(4)
    }

    fn width(&self) -> u16 {
        let label = self.labels.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        self.label_at().saturating_add(u16::try_from(label).unwrap_or(u16::MAX))
    }

    /// Draw the group with its top left at `x`, `y`, clipped to `clip`.
    fn draw(&self, frame: &mut Frame<'_>, x: u16, y: u16, clip: Rect) {
        let at = |dx: u16, dy: u16, width: u16, height: u16| {
            Rect::new(x.saturating_add(dx), y.saturating_add(dy), width, height).intersection(clip)
        };
        frame.render_widget(Paragraph::new("~"), at(0, 1, 1, 1));
        let big = BigText::builder()
            .pixel_size(PixelSize::Quadrant)
            .style(self.style.add_modifier(Modifier::BOLD))
            .lines(vec![Line::from(self.digits.clone())])
            .build();
        frame.render_widget(big, at(2, 0, self.label_at().saturating_sub(4), GROUP_H));
        for (label, dy) in self.labels.iter().zip([0, 2]) {
            let width = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
            frame.render_widget(Paragraph::new(label.clone()), at(self.label_at(), dy, width, 1));
        }
    }
}

/// The groups, built once a frame for the layout and the drawing.
pub(super) struct Counts {
    wifi: Group,
    /// `None` on a run started without Bluetooth.
    ble: Option<Group>,
}

impl Counts {
    pub(super) fn new(view: &View) -> Self {
        let ble = view.scans_bluetooth.then(|| Group::ble(&view.totals));
        Self { wifi: Group::wifi(&view.totals), ble }
    }

    /// The width the wide layout's counts column takes: [`WIDE_W`], or more when a group needs it.
    pub(super) fn wide_width(&self) -> u16 {
        let ble = self.ble.as_ref().map_or(0, Group::width);
        WIDE_W.max(self.wifi.width()).max(ble)
    }

    /// Where the second group starts beside the first, clear of it.
    fn second_at(&self) -> u16 {
        SECOND_AT.max(self.wifi.width().saturating_add(2))
    }

    /// Whether the groups take one group's height in `width`: both fit side by side, or there is
    /// only one.
    fn one_row_fits(&self, width: u16) -> bool {
        let Some(ble) = &self.ble else { return true };
        width >= self.second_at().saturating_add(ble.width())
    }

    /// The rows the narrow layout's counts band takes at `width`: one group's height for one
    /// group or two side by side, two when they stack.
    pub(super) fn band_height(&self, width: u16) -> u16 {
        if width < MIN_W {
            return 1;
        }
        if self.one_row_fits(width) { GROUP_H } else { 2 * GROUP_H }
    }

    /// Draw the counts into `area`: two stacked when `stacked` and the rows allow, side by side
    /// when the columns allow, and as text when the big glyphs do not fit.
    pub(super) fn draw(&self, frame: &mut Frame<'_>, area: Rect, stacked: bool) {
        let tall = area.height >= 2 * GROUP_H;
        let one_row = area.height >= GROUP_H && self.one_row_fits(area.width);
        if area.width < MIN_W || !(tall || one_row) {
            frame.render_widget(Paragraph::new(self.text_line()), area);
            return;
        }
        self.wifi.draw(frame, area.x, area.y, area);
        let Some(ble) = &self.ble else { return };
        if one_row && !(stacked && tall) {
            ble.draw(frame, area.x.saturating_add(self.second_at()), area.y, area);
        } else {
            ble.draw(frame, area.x, area.y.saturating_add(GROUP_H), area);
        }
    }

    /// The counts as one line, for a strip too small for big glyphs: ` ~95 APs  ~20 BLE`.
    fn text_line(&self) -> Line<'static> {
        let bold = |color| Style::new().fg(color).add_modifier(Modifier::BOLD);
        let mut spans =
            vec![Span::styled(format!(" ~{} APs", self.wifi.digits), bold(Color::Green))];
        if let Some(ble) = &self.ble {
            spans.push(Span::styled(format!("  ~{} BLE", ble.digits), bold(Color::Blue)));
        }
        Line::from(spans)
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use wartui_core::engine::Snapshot;

    use super::*;
    use crate::tui::draw;
    use crate::tui::fixtures::*;

    fn screen(snapshot: &Snapshot, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        terminal.draw(|frame| draw(frame, snapshot, &mut idle())).expect("drawing");
        terminal.backend().to_string()
    }

    /// `text` in big glyphs, as rows of text.
    fn big(text: &str) -> Vec<String> {
        let width = u16::try_from(text.chars().count()).unwrap() * GLYPH_W;
        let mut terminal = Terminal::new(TestBackend::new(width, GROUP_H)).expect("test backend");
        let big = BigText::builder()
            .pixel_size(PixelSize::Quadrant)
            .lines(vec![Line::from(text.to_owned())])
            .build();
        terminal.draw(|frame| frame.render_widget(big, frame.area())).expect("drawing");
        terminal.backend().to_string().lines().map(|l| l.trim_matches('"').to_owned()).collect()
    }

    #[test]
    fn counts_display_big_unique_counts_when_strip_is_wide() {
        let rendered = screen(&busy(), 120, 38);
        let lines: Vec<&str> = rendered.lines().collect();
        let ap = big("32");
        let row = lines.iter().position(|l| l.contains(ap[0].trim_end())).expect("the AP digits");
        for (i, glyphs) in ap.iter().enumerate() {
            assert!(lines[row + i].contains(glyphs.trim_end()), "{glyphs:?} in\n{rendered}");
        }
        // Stacked: the BLE group sits under the AP group.
        for (i, glyphs) in big("8").iter().enumerate() {
            assert!(lines[row + 4 + i].contains(glyphs.trim_end()), "{glyphs:?} in\n{rendered}");
        }
        assert!(lines[row].contains("unique APs"), "{rendered}");
        assert!(lines[row + 2].contains("640 wifi"), "{rendered}");
        assert!(lines[row + 4].contains("unique BLE"), "{rendered}");
        assert!(lines[row + 6].contains("160 bt"), "{rendered}");
        assert!(rendered.contains(" 800 sightings "), "the strip's title: {rendered}");
    }

    #[test]
    fn counts_display_big_unique_counts_side_by_side_when_screen_is_58_columns() {
        let rendered = screen(&busy(), 58, 26);
        let row = rendered.lines().find(|l| l.contains("unique APs")).expect("the AP label");
        assert!(row.contains("unique BLE"), "on one row: {rendered}");
    }

    #[test]
    fn counts_keep_big_digits_when_58_by_26_screen_shows_bluetooth_hint_and_unswept_warning() {
        // The header's longest scan state and an extra fault line must not cost the glance values.
        let mut snapshot = busy();
        snapshot.scan = Some(wartui_proto::fleet::ScanMode::WifiBluetooth);
        snapshot.ble_slot = None;
        snapshot.unreachable = wartui_proto::plan::ChannelPool::All.channels();
        let rendered = screen(&snapshot, 58, 26);
        assert!(rendered.contains("waiting for a second"), "the hint: {rendered}");
        assert!(rendered.contains("not scanned"), "the warning: {rendered}");
        let lines: Vec<&str> = rendered.lines().collect();
        let ap = lines.iter().position(|l| l.contains("unique APs")).expect("the AP label");
        assert!(lines[ap].contains("unique BLE"), "side by side: {rendered}");
        for (i, glyphs) in big("32").iter().enumerate() {
            assert!(lines[ap + i].contains(glyphs.trim_end()), "{glyphs:?} in\n{rendered}");
        }
    }

    #[test]
    fn counts_keep_big_digits_when_58_by_26_screen_shows_two_sources() {
        // The source line takes a row from the node grid, never from the glance values.
        let rendered = screen(&with_sources(), 58, 26);
        assert!(rendered.contains("phone Wi-Fi 1,204 · phone Bluetooth"), "the line: {rendered}");
        let lines: Vec<&str> = rendered.lines().collect();
        let ap = lines.iter().position(|l| l.contains("unique APs")).expect("the AP label");
        assert!(lines[ap].contains("unique BLE"), "side by side: {rendered}");
        for (i, glyphs) in big("32").iter().enumerate() {
            assert!(lines[ap + i].contains(glyphs.trim_end()), "{glyphs:?} in\n{rendered}");
        }
    }

    #[test]
    fn counts_stack_big_unique_counts_when_both_do_not_fit_beside_each_other() {
        // Five-glyph figures for both, so the pair is wider than the narrow strip.
        let mut snapshot = busy();
        snapshot.unique_wifi_aps = 1_230_000;
        snapshot.unique_ble_aps = 12_345;
        let rendered = screen(&snapshot, 58, 30);
        let lines: Vec<&str> = rendered.lines().collect();
        let ap = lines.iter().position(|l| l.contains("unique APs")).expect("the AP label");
        assert!(!lines[ap].contains("unique BLE"), "{rendered}");
        assert!(lines[ap + 4].contains("unique BLE"), "stacked under it: {rendered}");
        for (i, glyphs) in big("1.23M").iter().enumerate() {
            assert!(lines[ap + i].contains(glyphs.trim_end()), "{glyphs:?} in\n{rendered}");
        }
    }

    #[test]
    fn counts_fall_back_to_text_when_strip_is_under_four_rows() {
        let mut terminal = Terminal::new(TestBackend::new(60, 3)).expect("test backend");
        let counts = Counts::new(&view(&busy()));
        terminal.draw(|frame| counts.draw(frame, frame.area(), false)).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("~32 APs  ~8 BLE"), "{rendered}");
        assert!(!rendered.contains("unique APs"), "{rendered}");
    }

    /// [`busy`] started on Wi-Fi alone. Its Bluetooth totals stay, so the flag alone hides them.
    fn wifi_only() -> Snapshot {
        Snapshot { scans_bluetooth: false, ..busy() }
    }

    /// `counts` drawn alone in `width` by `height`, stacked when `stacked`.
    fn alone(snapshot: &Snapshot, width: u16, height: u16, stacked: bool) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        let counts = Counts::new(&view(snapshot));
        terminal.draw(|frame| counts.draw(frame, frame.area(), stacked)).expect("drawing");
        terminal.backend().to_string()
    }

    #[test]
    fn counts_leave_bluetooth_out_when_run_was_started_on_wifi_alone() {
        for (width, height) in [(58, 26), (120, 30), (120, 38)] {
            let rendered = screen(&wifi_only(), width, height);
            let lines: Vec<&str> = rendered.lines().collect();
            assert!(!rendered.contains("unique BLE"), "{width}x{height}: {rendered}");
            assert!(!rendered.contains("160 bt"), "{width}x{height}: {rendered}");
            // The AP digits stay big.
            let ap = lines.iter().position(|l| l.contains("unique APs")).expect("the AP label");
            for (i, glyphs) in big("32").iter().enumerate() {
                assert!(lines[ap + i].contains(glyphs.trim_end()), "{glyphs:?} in\n{rendered}");
            }
        }
        // Stacked, side by side, one group high, and as text.
        for (width, height, stacked) in
            [(29, 8, true), (56, 8, false), (56, 4, false), (24, 4, false), (60, 3, false)]
        {
            let rendered = alone(&wifi_only(), width, height, stacked);
            assert!(rendered.contains("APs"), "{width}x{height}: {rendered}");
            for bluetooth in ["BLE", " bt", "~8"] {
                assert!(
                    !rendered.contains(bluetooth),
                    "{bluetooth} at {width}x{height}: {rendered}"
                );
            }
        }
    }

    #[test]
    fn counts_show_zero_bluetooth_when_run_scans_it_and_heard_none() {
        let mut snapshot = busy();
        snapshot.unique_ble_aps = 0;
        snapshot.counters.ble_observations = 0;
        for (width, height) in [(58, 26), (120, 38)] {
            let rendered = screen(&snapshot, width, height);
            let lines: Vec<&str> = rendered.lines().collect();
            let ble = lines.iter().position(|l| l.contains("unique BLE")).expect("the BLE label");
            assert!(lines[ble + 2].contains("0 bt"), "{rendered}");
            for (i, glyphs) in big("0").iter().enumerate() {
                assert!(lines[ble + i].contains(glyphs.trim_end()), "{glyphs:?} in\n{rendered}");
            }
        }
        assert!(alone(&snapshot, 60, 3, false).contains("~32 APs  ~0 BLE"));
    }

    #[test]
    fn counts_take_one_group_of_room_when_run_was_started_on_wifi_alone() {
        // Figures whose pair stacks in a narrow band.
        let mut snapshot = busy();
        snapshot.unique_wifi_aps = 1_230_000;
        snapshot.unique_ble_aps = 12_345;
        assert_eq!(Counts::new(&view(&snapshot)).band_height(56), 2 * GROUP_H);
        snapshot.scans_bluetooth = false;
        let counts = Counts::new(&view(&snapshot));
        assert_eq!(counts.band_height(56), GROUP_H);
        assert_eq!(counts.wide_width(), counts.wifi.width().max(WIDE_W));
        // A long Bluetooth label widens the column only when it is shown.
        snapshot.counters.ble_observations = u64::MAX;
        assert_eq!(Counts::new(&view(&snapshot)).wide_width(), counts.wide_width());
        snapshot.scans_bluetooth = true;
        assert!(Counts::new(&view(&snapshot)).wide_width() > counts.wide_width());
    }
}
