//! Wi-Fi sightings per channel, one bar per channel of the pool the device holds, in scan-table
//! order, so a band the fleet is not hearing shows as a gap where its bars should be.
//!
//! Only the pool's channels are charted because the fleet sweeps no others: under `Us` or `Eu` a
//! bar for an unswept channel would take a column and say nothing. A sighting on a channel
//! outside the pool, heard from a neighbor or counted before a pool change, has no bar and still
//! counts in the strip's title. Before the device reports a pool the chart shows all of `All`.
//!
//! `tui-bar-graph` draws the bars and nothing else, so the axis and the channel labels are drawn
//! here by hand, aligned to the columns the bars are given. Channel 14 has no bar because it is in
//! no pool. Bluetooth is not charted, since a Bluetooth sighting has no channel.
//!
//! One row of labels names a few channels and leaves the rest to be counted from them. A number is
//! up to three columns wide and a channel is often one or two, so naming every channel would mean
//! writing the numbers down the screen, which is hard to read and takes rows from the bars.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use tui_bar_graph::{BarGraph, BarStyle, ColorMode};
use wartui_app::view::{ChannelBar, approx};

/// The columns the bars are laid out in: what each column holds, from 0 to 1, and the first
/// column of each bar.
struct Columns {
    values: Vec<f64>,
    first: Vec<usize>,
    cell: usize,
    bar: usize,
}

/// Lay `bars` out in `width` columns: `cell` columns per channel, a bar `cell - 1` wide and a
/// blank column after it, and one more blank column between bands. Below the width all that
/// takes, each channel gets one column and the bands touch.
fn columns(bars: &[ChannelBar], width: u16, highest: u64) -> Columns {
    let n = bars.len();
    let gaps = bars.iter().skip(1).filter(|b| b.starts_band).count();
    let width = usize::from(width);
    let banded = width >= n + gaps;
    let cell = if banded { ((width - gaps) / n).max(1) } else { 1 };
    let (bar, gap) = if cell >= 2 { (cell - 1, 1) } else { (1, 0) };
    let scale = highest.max(1) as f64;
    let mut values = Vec::with_capacity(width);
    let mut first = Vec::with_capacity(n);
    for (i, b) in bars.iter().enumerate() {
        if banded && b.starts_band && i > 0 {
            values.push(0.0);
        }
        first.push(values.len());
        values.extend(std::iter::repeat_n(b.sightings as f64 / scale, bar));
        values.extend(std::iter::repeat_n(0.0, gap));
    }
    Columns { values, first, cell, bar }
}

/// Draw the chart of `bars` into `area`: the axis at the left, the bars, and the channel labels
/// under them. The axis tops at the loudest charted channel.
///
/// It sheds by height: below four rows the labels go, which keeps three bar rows, and below two
/// the axis.
pub(super) fn draw_chart(frame: &mut Frame<'_>, area: Rect, bars: &[ChannelBar]) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let highest = bars.iter().map(|b| b.sightings).max().unwrap_or(0);
    let top = approx(highest.max(1));
    let label_w = u16::try_from(top.len()).unwrap_or(u16::MAX).max(3);
    let gutter = if area.height >= 2 { label_w + 1 } else { 0 };
    let plot_w = area.width.saturating_sub(gutter);
    let Columns { values, first, cell, bar } = columns(bars, plot_w, highest);
    let label_rows = u16::from(area.height >= 4);
    let bar_rows = area.height - label_rows;
    let plot = Rect { x: area.x + gutter, y: area.y, width: plot_w, height: bar_rows };

    if gutter > 0 {
        let w = usize::from(label_w);
        let axis: Vec<Line<'static>> = (0..bar_rows)
            .map(|row| match row {
                0 => format!("{top:>w$}┤"),
                r if r + 1 == bar_rows => format!("{:>w$}┤", 0),
                _ => format!("{:>w$}│", ""),
            })
            .map(Line::from)
            .collect();
        frame.render_widget(Paragraph::new(axis), Rect { width: gutter, height: bar_rows, ..area });
    }
    if plot.width > 0 && highest > 0 {
        let graph = BarGraph::new(values)
            .with_bar_style(BarStyle::Solid)
            .with_color_mode(ColorMode::VerticalGradient)
            .with_gradient(colorgrad::preset::viridis())
            .with_min(0.0)
            .with_max(1.0);
        frame.render_widget(graph, plot);
    }
    if label_rows > 0 && plot.width > 0 {
        let row = labels(bars, &first, cell, bar, usize::from(plot.width));
        let under = Rect { y: area.y + bar_rows, height: label_rows, ..plot };
        frame.render_widget(Paragraph::new(row), under);
    }
}

/// The label row under the bars, `width` columns wide, for bars starting at the columns in
/// `first`, `bar` columns wide and `cell` columns apart.
///
/// Labels are placed in order of priority: each band's first channel under its bar's first
/// column, the last channel ending under its bar's last column, then each guide under its bar's
/// first column. Guides need two columns per channel: with one, their labels would crowd the
/// bands'. A label that would run off the edge, or leave no blank column between it and one
/// already placed, is left out.
fn labels(bars: &[ChannelBar], first: &[usize], cell: usize, bar: usize, width: usize) -> String {
    let under = |wanted: fn(&ChannelBar) -> bool| {
        bars.iter()
            .zip(first)
            .filter(move |(b, _)| wanted(b))
            .map(|(b, &x)| (x, b.channel.to_string()))
    };
    let last = bars.last().zip(first.last()).map(|(b, &x)| {
        let text = b.channel.to_string();
        ((x + bar).saturating_sub(text.len()), text)
    });
    // The last channel may be a guide too, as 165 is under `Us`. It is named once.
    let last_x = first.last().copied();
    let guides = under(|b| b.guide).filter(|&(x, _)| cell >= 2 && Some(x) != last_x);

    let mut row = vec![' '; width];
    for (x, text) in under(|b| b.starts_band).chain(last).chain(guides) {
        let end = x + text.len();
        // The label's own columns and one either side, which the plot's edge may cut off.
        let around = x.saturating_sub(1)..(end + 1).min(width);
        if end > width || row[around].iter().any(|&c| c != ' ') {
            continue;
        }
        for (column, c) in row[x..end].iter_mut().zip(text.chars()) {
            *column = c;
        }
    }
    row.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use wartui_core::engine::Snapshot;
    use wartui_proto::plan::{ChannelPool, NUM_SCAN_CHANNELS};

    use super::*;
    use crate::tui::fixtures::{busy, view};

    /// The bars the view charts for `counts` under `pool`.
    fn bars(counts: &[u64; NUM_SCAN_CHANNELS as usize], pool: ChannelPool) -> Vec<ChannelBar> {
        view(&Snapshot { wifi_by_channel: *counts, pool: Some(pool), ..busy() }).chart
    }

    /// The chart for `counts` drawn alone at `width`×`height`, as rows of text.
    fn chart(
        counts: &[u64; NUM_SCAN_CHANNELS as usize],
        pool: ChannelPool,
        width: u16,
        height: u16,
    ) -> Vec<String> {
        let bars = bars(counts, pool);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        terminal.draw(|frame| draw_chart(frame, frame.area(), &bars)).expect("drawing");
        terminal.backend().to_string().lines().map(|l| l.trim_matches('"').to_owned()).collect()
    }

    fn sample() -> [u64; NUM_SCAN_CHANNELS as usize] {
        let mut counts = [0; NUM_SCAN_CHANNELS as usize];
        counts[0] = 280;
        counts[5] = 310;
        counts[10] = 50;
        counts[41] = 5;
        counts
    }

    /// The label row at two columns per channel, which 4 columns of axis and 85 of bars give
    /// every pool.
    fn two_column_labels(pool: ChannelPool) -> String {
        let rows = chart(&sample(), pool, 89, 9);
        rows[8].trim_end().to_owned()
    }

    #[test]
    fn chart_labels_guides_when_two_columns_per_channel_and_pool_is_all() {
        assert_eq!(
            two_column_labels(ChannelPool::All),
            "    1         6         11     36      52       100     116     132      149     165 177"
        );
    }

    #[test]
    fn chart_labels_guides_when_two_columns_per_channel_and_pool_is_us() {
        assert_eq!(
            two_column_labels(ChannelPool::Us),
            "    1         6         11 36      52       100     116     132      149   165"
        );
    }

    #[test]
    fn chart_omits_guide_when_it_would_touch_last_channel_label() {
        // 140 is placed before the guides, so 132 gives way to it.
        assert_eq!(
            two_column_labels(ChannelPool::Eu),
            "    1         6         11     36      52       100     116       140"
        );
    }

    #[test]
    fn chart_keeps_labels_apart_and_under_their_bars_when_width_varies() {
        for pool in [ChannelPool::All, ChannelPool::Us, ChannelPool::Eu] {
            let bars = bars(&sample(), pool);
            for width in 20..=400 {
                let rows = chart(&sample(), pool, width, 4);
                // Past the axis, whose "310" is the widest it holds.
                let labels = &rows[3][4..];
                let Columns { first, bar, .. } = columns(&bars, width - 4, 310);
                let mut from = 0;
                let mut named = Vec::new();
                // Two labels that touched would read as one number, which no bar has.
                for text in labels.split_whitespace() {
                    let x = from + labels[from..].find(text).expect("a label from this row");
                    from = x + text.len();
                    let i = bars
                        .iter()
                        .position(|b| b.channel.to_string() == text)
                        .unwrap_or_else(|| panic!("{text:?} at {width} for {pool:?}: {labels:?}"));
                    assert!(
                        first[i] == x || (i + 1 == bars.len() && first[i] + bar == from),
                        "{text} is not under its bar at {width} for {pool:?}: {labels:?}"
                    );
                    named.push(i);
                }
                assert_eq!(named.first(), Some(&0), "{width} for {pool:?}: {labels:?}");
                // Strictly: under `Us` 165 is the last channel and a guide, and is named once.
                assert!(named.is_sorted_by(|a, b| a < b), "{width} for {pool:?}: {labels:?}");
            }
        }
    }

    #[test]
    fn chart_gives_bars_every_row_but_one_when_nine_rows() {
        let rows = chart(&sample(), ChannelPool::All, 89, 9);
        // Channel 6 is the loudest, so its bar fills every bar row.
        assert!(rows[..8].iter().all(|row| row.contains('█')), "{rows:#?}");
        assert!(!rows[8].contains('█'), "{rows:#?}");
        assert!(rows[0].starts_with("310┤"), "{rows:#?}");
        assert!(rows[2].starts_with("   │"), "{rows:#?}");
        assert!(rows[7].starts_with("  0┤"), "{rows:#?}");
    }

    #[test]
    fn chart_names_each_band_when_one_column_per_channel() {
        let rows = chart(&sample(), ChannelPool::All, 56, 4);
        let labels = &rows[3];
        assert!(
            labels.starts_with("    1             36       100          149  177"),
            "{rows:#?}"
        );
    }

    #[test]
    fn chart_names_each_band_when_two_columns_per_channel_but_four_rows() {
        let rows = chart(&sample(), ChannelPool::All, 89, 4);
        let labels = &rows[3];
        let at: Vec<usize> = ["1 ", " 36 ", " 100 ", " 149 ", " 177"]
            .iter()
            .map(|label| labels.find(label).unwrap_or_else(|| panic!("{label:?}: {rows:#?}")))
            .collect();
        assert!(at.is_sorted(), "in band order: {rows:#?}");
        assert!(!labels.contains('█'), "a label row, not bars: {rows:#?}");
        assert!(rows[0].contains('█'), "over three bar rows: {rows:#?}");
    }

    #[test]
    fn chart_names_last_pool_channel_when_pool_is_eu() {
        // Two band gaps, not three: EU has no run at 149.
        let rows = chart(&sample(), ChannelPool::Eu, 56, 4);
        let labels = &rows[3];
        assert!(labels.starts_with("    1             36       100     140"), "{rows:#?}");
        assert!(!labels.contains("149"), "{rows:#?}");
    }

    #[test]
    fn chart_omits_last_channel_label_when_it_would_touch_band_label() {
        let rows = chart(&sample(), ChannelPool::Us, 56, 4);
        let labels = &rows[3];
        assert!(labels.starts_with("    1           36       100          149"), "{rows:#?}");
        assert!(!labels.contains("165"), "{rows:#?}");
    }

    #[test]
    fn chart_scales_to_charted_channels_when_loudest_is_outside_pool() {
        let mut counts = sample();
        counts[41] = 5000;
        let rows = chart(&counts, ChannelPool::Us, 89, 9);
        assert!(rows[0].starts_with("310┤"), "{rows:#?}");
    }

    #[test]
    fn chart_draws_bars_only_when_area_is_tiny() {
        let rows = chart(&sample(), ChannelPool::All, 30, 1);
        assert!(!rows[0].contains('┤'), "no axis: {rows:?}");
        assert!(rows[0].contains('█'), "but bars: {rows:?}");
        for pool in [ChannelPool::All, ChannelPool::Eu, ChannelPool::Us] {
            let bars = bars(&sample(), pool);
            for (width, height) in [(0, 0), (1, 1), (3, 2), (10, 3), (44, 5)] {
                let mut terminal =
                    Terminal::new(TestBackend::new(width, height)).expect("test backend");
                terminal.draw(|frame| draw_chart(frame, frame.area(), &bars)).expect("drawing");
            }
        }
    }

    #[test]
    fn chart_draws_no_bars_when_nothing_was_heard() {
        let rows = chart(&[0; NUM_SCAN_CHANNELS as usize], ChannelPool::All, 89, 9);
        assert!(rows.iter().all(|row| !row.contains('█')), "{rows:#?}");
        assert!(rows[0].starts_with("  1┤"), "{rows:#?}");
    }
}
