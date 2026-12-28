//! The fault box is empty on a clean run. Counts a healthy capture also produces, such
//! as refused sightings and duplicate batches, sit outside it, so a clean run looks
//! clean.
//!
//! What the operator should know that is no fault takes a plain line of its own
//! ([`note_line`]): a full pending buffer, a USB host holding the device this Bluetooth host
//! reaches, the transport waiting on the OS's pairing dialog or past it on the device's answer, or
//! a device a minor apart from this build. The link is down in the middle three, but nothing is
//! broken.
//!
//! A device this build reads only for its frozen core is the first fault, in place of the link's:
//! it names both versions and the fix (`crate::text::incompatible_text`).
//!
//! The receivers on the host beside the fleet share one line ([`source_spans`]), and only when
//! the capture has one, so a fleet-only screen is unchanged. Each names the source as the operator
//! knows it and says its count or why it has none, green while it runs and yellow when it does not.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use wartui_app::view::{Fault, Note, RejectsFrom, SourceRow, View, listed_channels};
use wartui_core::engine::WriteFailure;
use wartui_core::source::SourceState;
use wartui_proto::link::HOST_SILENCE_SECS;
use wartui_proto::reset::ResetCause;

use super::format::channel_set;
use super::ui::Ui;
use crate::text::{incompatible_text, minor_apart_text, rows_not_saved, thousands};

/// Draw the footer into `area`. `faults` are already wrapped by [`fault_lines`].
pub(super) fn draw_footer(
    frame: &mut Frame<'_>,
    area: Rect,
    view: &View,
    ui: &Ui,
    faults: &[String],
) {
    let t = view.totals;
    let mut lines = Vec::new();

    // A notice replaces the key help and totals for a few seconds. It says what just
    // happened, such as a refused key, and the totals will still be
    // there next frame.
    if let Some(notice) = ui.notice(view.now_ms) {
        lines.push(Line::from(Span::styled(
            format!(" {notice}"),
            Style::new().fg(Color::Black).bg(Color::Yellow),
        )));
    } else {
        let mut spans = vec![Span::styled(
            " q quit  ↑↓←→ select  c settings  g gps ",
            Style::new().fg(Color::Black).bg(Color::Gray).add_modifier(Modifier::BOLD),
        )];
        spans.push(Span::raw(format!(
            "  seen {}  check-ins {}  saved {}",
            thousands(t.sightings),
            thousands(t.heartbeats),
            thousands(t.stored)
        )));
        if t.batches_lost > 0 {
            spans.push(Span::raw(format!("  lost {}", thousands(t.batches_lost))));
        }
        lines.push(Line::from(spans));
    }

    // Under the totals, which count its sightings too. The paragraph clips it to the width.
    if !view.sources.is_empty() {
        lines.push(Line::from(source_spans(&view.sources)));
    }

    // Each on its own line, plain, so a notice never hides it and nothing reads it as a fault.
    for note in &view.notes {
        lines.push(Line::from(note_line(note)));
    }

    // Already fitted by `fault_lines`, so nothing here is clipped.
    for fault in faults {
        lines.push(Line::from(Span::styled(fault.clone(), Style::new().fg(Color::Yellow))));
    }

    frame.render_widget(Paragraph::new(lines).dim(), area);
}

/// The host sources' line, each in its color, ` · ` between them.
fn source_spans(sources: &[SourceRow]) -> Vec<Span<'static>> {
    let mut spans = vec![Span::raw("  ")];
    for (i, source) in sources.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" · "));
        }
        let text = source_text(source);
        spans.push(match source_color(source.state) {
            Some(color) => Span::styled(text, Style::new().fg(color)),
            None => Span::raw(text),
        });
    }
    spans
}

/// One host source: its name, then its count or why it has none.
pub(super) fn source_text(source: &SourceRow) -> String {
    let name = crate::text::source_name(Some(source.kind), Some(source.radio));
    let state = crate::text::source_state_text(source.state, source.recorded);
    format!("{name} {state}")
}

/// A source's color: green while it runs, yellow while it should and does not or has its 6 GHz
/// off, and the footer's own for one turned off.
const fn source_color(state: SourceState) -> Option<Color> {
    match state {
        SourceState::Running => Some(Color::Green),
        SourceState::SixGhzOff
        | SourceState::Waiting
        | SourceState::Silent
        | SourceState::RadioOff
        | SourceState::Refused
        | SourceState::Absent => Some(Color::Yellow),
        SourceState::Off => None,
    }
}

/// A note's line. None is wrapped, so each stays short of an 80-column terminal: the transport
/// words its notices to fit.
///
/// A full pending buffer is worded as `wartui analyze` words it. Plain, not yellow, because it is
/// normal in a dense area.
pub(super) fn note_line(note: &Note) -> String {
    match note {
        Note::LowSpace { free, reserve } => {
            format!("  {}", crate::text::low_space_text(*free, *reserve))
        }
        Note::BufferFull { wifi, bluetooth } => {
            let line = crate::text::buffer_full(*wifi, *bluetooth).unwrap_or_default();
            format!("  {line}")
        }
        Note::UsbHoldsBridge => {
            format!(
                "  link down: {}; back {HOST_SILENCE_SECS} s after USB stops",
                wartui_bridge::USB_TOOK_DEVICE
            )
        }
        Note::WaitingOnPairing { notice } | Note::WaitingOnReady { notice } => {
            format!("  {notice}")
        }
        Note::BridgeMinorApart { bridge, host, older } => {
            format!("  {}", minor_apart_text(*bridge, *host, *older))
        }
        Note::DeafRecalibrated { node, channels } => {
            format!("  {node} was deaf on {}; recalibrated", listed_channels(channels))
        }
    }
}

/// Every fault's line, most urgent first.
pub(super) fn fault_texts(view: &View) -> Vec<String> {
    view.faults.iter().map(fault_line).collect()
}

/// A fault's line, before [`fault_lines`] fits it to the width.
fn fault_line(fault: &Fault) -> String {
    match fault {
        Fault::BridgeIncompatible { bridge, host, standing } => {
            incompatible_text(*bridge, *host, *standing)
        }
        Fault::LinkDown(link) => format!("link down: {}", link.detail),
        Fault::WriteFailed { rows, failure } => {
            let what = match failure {
                WriteFailure::Full => "disk full",
                WriteFailure::Other => "write failed",
            };
            format!("{what}: {}", rows_not_saved(*rows))
        }
        Fault::StoreDropped { rows } => format!("not saved {}", thousands(*rows)),
        Fault::Unswept { pool, channels } => format!(
            "channels {pool}: {} not scanned, no node can tune to them",
            crate::text::channel_list(channel_set(channels))
        ),
        // Plain at its source (`wartui_desktop::gps`), so shown whole, as a link's reason is.
        // Only the host's own reader raises it, never the device's receiver, so it names the PC.
        Fault::GpsUnreadable { reason } => format!("this PC's gps unreadable: {reason}"),
        // `--gps-baud` is blamed only when the operator set it.
        Fault::GpsRejects { lines, from } => {
            let rejected = thousands(*lines);
            match from {
                RejectsFrom::Bridge => {
                    format!(
                        "gps: {rejected} unreadable lines and no fix from the device's receiver"
                    )
                }
                RejectsFrom::PinnedBaud => {
                    format!("gps: {rejected} unreadable lines and no fix — wrong --gps-baud?")
                }
                RejectsFrom::Port { port, baud } => {
                    format!("gps: {rejected} unreadable lines and no fix from {port} @{baud}")
                }
                RejectsFrom::Unknown => format!("gps: {rejected} unreadable lines and no fix"),
            }
        }
        Fault::Undecodable { frames } => format!("undecodable {}", thousands(*frames)),
        Fault::Garbled { frames } => format!("garbled {}", thousands(*frames)),
        Fault::Incompatible { frames } => {
            format!("{} frames from an older firmware — update", thousands(*frames))
        }
        Fault::BridgeDropped { frames } => format!("device dropped {}", thousands(*frames)),
        Fault::BridgeRestarted { cause } => restart_line(*cause).to_owned(),
        Fault::FanStopped { duty_pct } => {
            format!("fan stopped at {duty_pct}%: unplugged or stalled")
        }
        Fault::NodeRestarted { node, cause, times } => {
            let times = if *times > 1 { format!(" (×{times})") } else { String::new() };
            format!("{node} restarted: {cause}{times}")
        }
        Fault::StillDeaf { node, channels, recalibrated: true } => format!(
            "{node} still deaf on {} after recalibrating; select it and press p",
            listed_channels(channels)
        ),
        Fault::StillDeaf { node, channels, recalibrated: false } => format!(
            "{node} deaf on {}; select it and press p to power-cycle it",
            listed_channels(channels)
        ),
    }
}

/// The fault-box line for a device restart.
fn restart_line(cause: ResetCause) -> &'static str {
    match cause {
        // Never a fault, so never asked for.
        ResetCause::PowerOn => "device powered on",
        ResetCause::Software => "device rebooted (firmware reset)",
        ResetCause::Watchdog => "device rebooted (watchdog)",
        ResetCause::Lockup => "device rebooted (CPU lockup)",
        ResetCause::Brownout => "device rebooted (brownout)",
        ResetCause::External => "device rebooted (reset over USB)",
        ResetCause::Unknown => "device rebooted (cause unknown)",
    }
}

/// The width under which the fault box takes a line more.
const NARROW_COLUMNS: usize = 80;

/// The most lines the fault box takes at `width` before it summarizes, so the node blocks keep
/// their room.
///
/// Under [`NARROW_COLUMNS`] it takes 4 rather than 3: a small screen's lines hold less, and the
/// reason that names a fix is the longest.
fn max_fault_lines(width: usize) -> usize {
    if width < NARROW_COLUMNS { 4 } else { 3 }
}

/// Wrap faults on words to the terminal width rather than let it clip them.
///
/// The most important fault is usually the longest, because it carries an OS error.
/// Clipped, it would be the one that disappears.
pub(super) fn fault_lines(faults: &[String], width: u16) -> Vec<String> {
    // Nobody reads a terminal this narrow, but the arithmetic must still terminate.
    let width = usize::from(width).max(8);
    let max = max_fault_lines(width);
    let (mut lines, ends) = pack(faults, width);
    if lines.len() <= max {
        return lines;
    }
    // Drop whole lines, never part of one. "+2 more" glued onto half of "Permission
    // denied (os error 13)" looks complete and says something else.
    let kept = max - 1;
    // A fault the cut splits counts as hidden.
    let hidden = ends.iter().filter(|end| **end >= kept).count();
    lines.truncate(kept);
    lines.push(marker(hidden, width));
    lines
}

/// Lay the faults out in as many lines as they take.
///
/// Returns the lines, and for each fault the last line it reaches. That tells the
/// caller which faults a cut would hide.
fn pack(faults: &[String], width: usize) -> (Vec<String>, Vec<usize>) {
    let mut lines: Vec<String> = Vec::new();
    let mut ends = Vec::with_capacity(faults.len());
    for fault in faults {
        let room = |line: &String| line.chars().count() + 2 + fault.chars().count() <= width;
        if lines.last().is_some_and(room) {
            if let Some(line) = lines.last_mut() {
                line.push_str("  ");
                line.push_str(fault);
            }
        } else {
            lines.extend(chunks(fault, width));
        }
        ends.push(lines.len().saturating_sub(1));
    }
    (lines, ends)
}

/// How much is not on screen, in the widest wording that fits.
fn marker(hidden: usize, width: usize) -> String {
    let count = format!("+{hidden}");
    for wording in [format!("  +{hidden} more"), format!("+{hidden} more"), count.clone()] {
        if wording.chars().count() <= width {
            return wording;
        }
    }
    // Narrower than "+1" is not a real terminal either, but the marker itself must
    // not be clipped.
    count.chars().take(width).collect()
}

/// One fault, wrapped on words across as many lines as it needs.
///
/// A word joins the line while it fits, and the space at a break is dropped. An address
/// (`https://`) takes a line of its own, whole, so an operator can read or copy it at a glance;
/// [`wartui_bridge::RECOVERY_ADDRESS`] fits a line at 58 columns. A word wider than the line
/// starts a fresh one and is split at the line's end, so nothing is wider than the frame.
fn chunks(fault: &str, width: usize) -> Vec<String> {
    let room = width.saturating_sub(2).max(1);
    let indent = |line: &[char]| format!("  {}", line.iter().collect::<String>());
    let mut out = Vec::new();
    let mut line: Vec<char> = Vec::new();
    // The line holds an address, so the next word starts a fresh one.
    let mut closed = false;
    for word in fault.split_whitespace() {
        let address = word.starts_with("https://");
        let word: Vec<char> = word.chars().collect();
        if !closed && !address && !line.is_empty() && line.len() + 1 + word.len() <= room {
            line.push(' ');
            line.extend(word);
            continue;
        }
        if !line.is_empty() {
            out.push(indent(&line));
            line.clear();
        }
        let mut rest = word.as_slice();
        while rest.len() > room {
            let (head, tail) = rest.split_at(room);
            out.push(indent(head));
            rest = tail;
        }
        line.extend_from_slice(rest);
        closed = address;
    }
    if !line.is_empty() {
        out.push(indent(&line));
    }
    out
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use wartui_bridge::{BridgeCore, DisconnectCause, TransportError};
    use wartui_core::engine::{Counters, Snapshot};
    use wartui_core::gps::{GpsCounters, GpsStatus};
    use wartui_core::position::PositionSource;
    use wartui_core::space::{RESERVE, WARN};
    use wartui_proto::bus::Version;
    use wartui_proto::fan::{FanDuty, FanStats};
    use wartui_proto::link::{BRIDGE_VERSION, End, Standing, Trial, USB_TOOK_BRIDGE};
    use wartui_proto::plan::{ChannelPool, ChannelSet, IndexRun};

    use super::*;
    use crate::tui::draw;
    use crate::tui::fixtures::*;

    /// The fault box's lines for `snapshot`, before they are fitted.
    fn faults(snapshot: &Snapshot) -> Vec<String> {
        fault_texts(&view(snapshot))
    }

    /// The line of the first of `snapshot`'s notes that `pick` takes.
    fn note(snapshot: &Snapshot, pick: fn(&Note) -> bool) -> Option<String> {
        view(snapshot).notes.iter().find(|note| pick(note)).map(note_line)
    }

    /// The takeover's line, while a USB host holds the device.
    fn takeover_line(snapshot: &Snapshot) -> Option<String> {
        note(snapshot, |note| matches!(note, Note::UsbHoldsBridge))
    }

    /// The transport's waiting notice, while it waits on pairing or the device's answer.
    fn waiting_line(snapshot: &Snapshot) -> Option<String> {
        note(snapshot, |note| {
            matches!(note, Note::WaitingOnPairing { .. } | Note::WaitingOnReady { .. })
        })
    }

    #[test]
    fn view_displays_faults_only_when_they_have_occurred() {
        let mut clean = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
        clean.draw(|frame| draw(frame, &empty(), &mut idle())).expect("drawing");
        assert!(!clean.backend().to_string().contains("dropped"));

        let mut faulty = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
        faulty.draw(|frame| draw(frame, &busy(), &mut idle())).expect("drawing");
        let rendered = faulty.backend().to_string();
        assert!(rendered.contains("not saved 7"));
        assert!(rendered.contains("older firmware"));
    }

    const BUSY: &str = "could not open /dev/cu.usbmodem101: Device or resource busy";

    /// The lines' text without their indent, joined as the words of one sentence.
    fn rejoined(lines: &[String]) -> String {
        lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn fault_lines_wraps_long_message_when_fault_exceeds_terminal_width() {
        // Unwrapped, a narrow terminal would show only the first clause.
        let fault = format!("link down: {BUSY}");
        let lines = fault_lines(std::slice::from_ref(&fault), 40);
        assert!(lines.len() > 1, "it does not fit on one line: {lines:?}");
        assert!(lines.iter().all(|l| l.chars().count() <= 40), "{lines:?}");
        assert_eq!(rejoined(&lines), fault, "every word of it is on screen somewhere");
    }

    #[test]
    fn fault_lines_shows_whole_link_down_reason_when_terminal_is_58_columns_or_wider() {
        // From the HackberryPi's width up. `Forbidden` and the listing reasons grow with their
        // paths and labels, so this pins the usual ones. It leaves out a reason that carries an
        // OS error (`Open`) or a sweep's list of boards, which have no bound, and the connect
        // timeout, whose wording is private to `wartui-bridge`.
        let reasons = [
            TransportError::NoBridgeFound,
            TransportError::MaybeNotBonded { bridge: "44:C0".to_owned() },
            TransportError::NotBonded { bridge: "44:C0".to_owned() },
            TransportError::Forbidden { port: "/dev/ttyACM0".to_owned() },
            TransportError::NoAdapter,
            TransportError::NotFound { bridge: Some("44:C0".to_owned()), secs: 12 },
            TransportError::NotFound { bridge: None, secs: 12 },
            TransportError::SeveralAdvertising { bridges: "44:C0, A1:B0".to_owned() },
            TransportError::AmbiguousBridge { boards: "/dev/ttyACM0, /dev/ttyACM1".to_owned() },
            TransportError::NoSuchBridge { spec: "44:C0".to_owned() },
            TransportError::AmbiguousName {
                spec: "44:C0".to_owned(),
                boards: "02:00:5E:10:44:C0, 02:00:5E:11:44:C0".to_owned(),
            },
        ];
        for reason in reasons {
            let fault = format!("link down: {reason}");
            for width in 58..=140_u16 {
                let lines = fault_lines(std::slice::from_ref(&fault), width);
                let room = usize::from(width);
                assert!(lines.iter().all(|l| l.chars().count() <= room), "at {width}: {lines:?}");
                assert!(
                    !lines.iter().any(|l| l.trim().starts_with('+')),
                    "cut at {width}: {lines:?}"
                );
                assert_eq!(rejoined(&lines), fault, "at {width}: {lines:?}");
            }
        }
    }

    #[test]
    fn fault_line_never_says_jargon_when_wording_any_fault_or_note() {
        let host = BRIDGE_VERSION;
        let mut faults = vec![
            Fault::WriteFailed { rows: 7, failure: WriteFailure::Full },
            Fault::WriteFailed { rows: 7, failure: WriteFailure::Other },
            Fault::StoreDropped { rows: 7 },
            Fault::Unswept { pool: ChannelPool::All, channels: vec![0] },
            Fault::GpsUnreadable { reason: "no such file".to_owned() },
            Fault::Undecodable { frames: 1 },
            Fault::Garbled { frames: 1 },
            Fault::Incompatible { frames: 1 },
            Fault::BridgeDropped { frames: 1 },
            Fault::FanStopped { duty_pct: 40 },
            Fault::NodeRestarted { node: "N4".to_owned(), cause: ResetCause::Brownout, times: 2 },
            Fault::StillDeaf { node: "N10".to_owned(), channels: vec![48, 64], recalibrated: true },
            Fault::StillDeaf { node: "N10".to_owned(), channels: vec![48], recalibrated: false },
        ];
        let standings = [
            Standing::Same,
            Standing::Fewer { older: End::Bridge },
            Standing::Apart { older: End::Bridge },
            Standing::Apart { older: End::Host },
            Standing::OtherBuild,
        ];
        faults.extend(standings.map(|standing| Fault::BridgeIncompatible {
            bridge: host,
            host,
            standing,
        }));
        let rejects = [
            RejectsFrom::Bridge,
            RejectsFrom::PinnedBaud,
            RejectsFrom::Port { port: "/dev/ttyUSB0".to_owned(), baud: 9600 },
            RejectsFrom::Unknown,
        ];
        faults.extend(rejects.map(|from| Fault::GpsRejects { lines: 300, from }));
        let causes = [
            ResetCause::PowerOn,
            ResetCause::Software,
            ResetCause::Watchdog,
            ResetCause::Lockup,
            ResetCause::Brownout,
            ResetCause::External,
            ResetCause::Unknown,
        ];
        faults.extend(causes.map(|cause| Fault::BridgeRestarted { cause }));
        // The link's own reasons are the transport's words (`wartui-bridge`).
        let reasons = [
            TransportError::NoBridgeFound,
            TransportError::NoSuchBridge { spec: "44:C0".to_owned() },
            TransportError::AmbiguousBridge { boards: "/dev/ttyACM0, /dev/ttyACM1".to_owned() },
            TransportError::AmbiguousName {
                spec: "44:C0".to_owned(),
                boards: "02:00:5E:10:44:C0, 02:00:5E:11:44:C0".to_owned(),
            },
            TransportError::NotFound { bridge: Some("44:C0".to_owned()), secs: 12 },
            TransportError::NotFound { bridge: None, secs: 12 },
            TransportError::SeveralAdvertising { bridges: "44:C0, A1:B0".to_owned() },
            TransportError::NotBonded { bridge: "44:C0".to_owned() },
            TransportError::MaybeNotBonded { bridge: "44:C0".to_owned() },
        ];
        let mut lines: Vec<String> = faults.iter().map(fault_line).collect();
        lines.extend(reasons.iter().map(|reason| format!("link down: {reason}")));
        let notes = [
            Note::LowSpace { free: 812 << 20, reserve: RESERVE },
            Note::BufferFull { wifi: 3, bluetooth: 1 },
            Note::UsbHoldsBridge,
            Note::BridgeMinorApart { bridge: host, host, older: End::Bridge },
            Note::BridgeMinorApart { bridge: host, host, older: End::Host },
            Note::DeafRecalibrated { node: "N10".to_owned(), channels: vec![48] },
        ];
        lines.extend(notes.iter().map(note_line));
        for line in lines {
            assert!(!line.trim().is_empty());
            assert_eq!(crate::text::jargon_in(&line), None, "{line}");
        }
        assert!(wartui_bridge::NO_FIRMWARE_P4.ends_with(wartui_bridge::RECOVERY_ADDRESS));
    }

    #[test]
    fn fault_line_names_node_channels_and_key_when_node_is_still_deaf() {
        let still =
            Fault::StillDeaf { node: "N10".to_owned(), channels: vec![48], recalibrated: true };
        assert_eq!(
            fault_line(&still),
            "N10 still deaf on 48 after recalibrating; select it and press p"
        );
        let kept = Fault::StillDeaf {
            node: "N12".to_owned(),
            channels: vec![48, 64],
            recalibrated: false,
        };
        assert_eq!(
            fault_line(&kept),
            "N12 deaf on 48, 64; select it and press p to power-cycle it"
        );
    }

    #[test]
    fn note_line_names_node_and_channels_when_deaf_node_is_recalibrated() {
        let note = Note::DeafRecalibrated { node: "N10".to_owned(), channels: vec![48] };
        assert_eq!(note_line(&note), "  N10 was deaf on 48; recalibrated");
    }

    #[test]
    fn fault_line_names_cause_and_rows_when_writes_fail() {
        let line = |rows, failure| fault_line(&Fault::WriteFailed { rows, failure });
        assert_eq!(line(1_204, WriteFailure::Full), "disk full: 1,204 rows not saved");
        assert_eq!(line(1_204, WriteFailure::Other), "write failed: 1,204 rows not saved");
        assert_eq!(line(1, WriteFailure::Full), "disk full: 1 row not saved");
    }

    #[test]
    fn note_line_gives_both_figures_within_58_columns_when_space_is_low() {
        let line = |free| note_line(&Note::LowSpace { free, reserve: RESERVE });
        assert_eq!(line(812 << 20), "  disk 812 MB free: the capture stops at 256 MB");
        // Rounded down, so just under the reserve never reads as at it.
        assert_eq!(line(RESERVE - 1), "  disk 255 MB free: the capture stops at 256 MB");
        let widest = line(WARN - 1);
        assert_eq!(widest, "  disk 1023 MB free: the capture stops at 256 MB");
        assert!(widest.chars().count() <= 58, "{widest}");
    }

    #[test]
    fn fault_lines_shows_write_failure_on_one_line_when_terminal_is_58_columns() {
        for failure in [WriteFailure::Full, WriteFailure::Other] {
            let fault = fault_line(&Fault::WriteFailed { rows: 999_999_999_999, failure });
            let lines = fault_lines(std::slice::from_ref(&fault), 58);
            assert_eq!(lines, [format!("  {fault}")]);
        }
    }

    #[test]
    fn fault_lines_keeps_link_down_fix_when_second_fault_cuts_reason() {
        // Each reason leads with its fix, so a cut costs the explanation. The second fault takes
        // two lines up to 80 columns, so it always overflows the box. No device found takes 3
        // lines alone: whole under 80 columns, with the second fault cut, and cut at 80.
        let port = "/dev/serial/by-id/usb-u-blox_AG_-_www.u-blox.com_u-blox_GNSS_receiver-if00";
        let second = format!("gps: 300 unreadable lines and no fix from {port} @9600");
        let cases = [
            (
                TransportError::MaybeNotBonded { bridge: "44:C0".to_owned() },
                "`wartui bluetooth pair --device 44:C0`",
            ),
            (TransportError::NoBridgeFound, "--device PATH"),
        ];
        for (reason, fix) in cases {
            let faults = [format!("link down: {reason}"), second.clone()];
            for width in [58_u16, 70, 80] {
                let lines = fault_lines(&faults, width);
                let (last, shown) = lines.split_last().expect("a line");
                assert!(
                    last.starts_with("  +") && last.ends_with(" more"),
                    "at {width}: {lines:?}"
                );
                assert!(rejoined(shown).contains(fix), "at {width}: {lines:?}");
            }
        }
    }

    #[test]
    fn fault_lines_takes_four_lines_when_terminal_is_under_80_columns() {
        // A sweep of three silent CH343s, as `serial` words it, takes 4 lines at 79 and at 80.
        let silent: Vec<String> = (0..3)
            .map(|n| format!("nothing on /dev/ttyACM{n} answered the link protocol in 3000ms"))
            .collect();
        let fault = format!(
            "link down: swept 3 boards and none answered the link protocol: {}",
            silent.join("; ")
        );
        let narrow = fault_lines(std::slice::from_ref(&fault), 79);
        assert_eq!(narrow.len(), 4, "{narrow:?}");
        assert_eq!(rejoined(&narrow), fault, "whole: {narrow:?}");

        let wide = fault_lines(std::slice::from_ref(&fault), 80);
        assert_eq!(wide.len(), 3, "{wide:?}");
        assert_eq!(wide.last().map(String::as_str), Some("  +1 more"), "{wide:?}");
    }

    #[test]
    fn fault_lines_breaks_at_spaces_when_fault_wraps() {
        let fault = "the device answered nothing within the window, so the port was closed";
        let lines = fault_lines(&[fault.to_owned()], 40);
        assert!(lines.len() > 1, "{lines:?}");
        let words: Vec<&str> = lines.iter().flat_map(|l| l.split_whitespace()).collect();
        assert_eq!(words, fault.split(' ').collect::<Vec<_>>(), "no word is split: {lines:?}");

        // A word wider than the line is split at the line's end, every character kept.
        let path = "/dev/serial/by-id/usb-1a86_USB_Single_Serial_5A7B-if00";
        let lines = fault_lines(&[path.to_owned()], 20);
        assert!(lines.iter().all(|l| l.chars().count() <= 20), "{lines:?}");
        assert_eq!(lines.iter().map(|l| l.trim()).collect::<String>(), path, "{lines:?}");
    }

    #[test]
    fn fault_lines_combines_messages_into_one_line_when_faults_fit_within_width() {
        let faults = ["not saved 7".to_owned(), "unparsed 3".to_owned()];
        assert_eq!(fault_lines(&faults, 200), vec!["  not saved 7  unparsed 3".to_owned()]);
    }

    #[test]
    fn fault_lines_appends_overflow_count_when_faults_exceed_footer_capacity() {
        let faults: Vec<String> = (0..12).map(|n| format!("fault number {n} of twelve")).collect();
        let lines = fault_lines(&faults, 40);
        assert_eq!(lines.len(), max_fault_lines(40), "the node blocks keep the rest of the screen");
        assert!(lines.iter().all(|l| l.chars().count() <= 40), "{lines:?}");
        let last = lines.last().expect("a line");
        assert!(last.contains("more"), "how many are not shown: {last}");
    }

    #[test]
    fn chunks_gives_address_its_own_line_when_it_would_fit_after_preceding_words() {
        let fault = "No firmware? See https://example.com/recovery and retry";
        let lines = chunks(fault, 200);
        assert_eq!(lines, ["  No firmware? See", "  https://example.com/recovery", "  and retry"]);
    }

    #[test]
    fn chunks_splits_address_on_lines_of_its_own_when_address_is_wider_than_line() {
        // Nothing is wider than the frame, and the address still shares no line.
        let fault = format!("See {} now", wartui_bridge::RECOVERY_ADDRESS);
        let lines = chunks(&fault, 30);
        assert_eq!(
            lines,
            ["  See", "  https://github.com/wowy/wart", "  ui#recovering-a-device", "  now"]
        );
    }

    #[test]
    fn fault_lines_appends_truncated_indicator_when_single_fault_exceeds_box_capacity() {
        // Four lines of twenty columns cannot hold this, and the half that names
        // the fix is the half that goes.
        let fault = format!("link down: {BUSY}");
        let lines = fault_lines(std::slice::from_ref(&fault), 20);
        assert_eq!(lines.len(), max_fault_lines(20), "{lines:?}");
        let (last, shown) = lines.split_last().expect("a line");
        assert_eq!(last, "  +1 more", "the operator is told the reason is cut short");
        let shown = rejoined(shown);
        assert!(fault.starts_with(&shown), "what is shown is really the start of it: {shown}");
    }

    #[test]
    fn fault_lines_preserves_preceding_messages_when_overflow_notice_is_added() {
        // The marker takes its own line. Taking its room from the last fault would
        // leave a sentence that looks complete and says something the OS never said.
        // At 25 columns the first fault alone fills the box, and the second overflows it.
        let faults = [format!("link down: {BUSY}"), "not saved 4".to_owned()];
        let lines = fault_lines(&faults, 25);
        let (last, shown) = lines.split_last().expect("a line");
        assert_eq!(last, "  +2 more", "both faults are cut, and it says so: {lines:?}");
        assert!(
            shown.iter().all(|l| !l.contains('+')),
            "no fault shares a line with the notice: {lines:?}"
        );
        let shown = rejoined(shown);
        assert!(faults[0].starts_with(&shown), "{shown}");
    }

    #[test]
    fn fault_lines_keeps_overflow_notice_within_bounds_when_terminal_width_is_narrow() {
        // Nobody uses a terminal this narrow, but nothing the footer draws may be
        // wider than the frame.
        let faults: Vec<String> = (0..2000).map(|n| format!("fault {n}")).collect();
        for width in [1_u16, 8, 12] {
            let lines = fault_lines(&faults, width);
            let room = usize::from(width).max(8);
            assert!(lines.iter().all(|l| l.chars().count() <= room), "at {width}: {lines:?}");
            assert!(lines.last().expect("a line").contains('+'), "at {width}: {lines:?}");
        }
    }

    #[test]
    fn view_displays_link_down_reason_when_terminal_is_narrow() {
        let mut snapshot = empty();
        snapshot.link_error = Some(BUSY.to_owned());
        let mut terminal = Terminal::new(TestBackend::new(60, 24)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let screen = terminal.backend().to_string();
        assert!(screen.contains("link down"), "{screen}");
        // The tail of the reason names the fix.
        assert!(screen.contains("busy"), "{screen}");
    }

    /// The screen drawn at `width` by `height` when no device answers.
    fn no_device_screen(width: u16, height: u16) -> String {
        let mut snapshot = empty();
        snapshot.link_error = Some(TransportError::NoBridgeFound.to_string());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        terminal.backend().to_string()
    }

    #[test]
    fn view_displays_recovery_address_on_its_own_line_when_no_bridge_is_found() {
        // The HackberryPi's screen and a laptop's. The address ends the reason, whole on its
        // line, so an operator can read or copy it.
        for (width, height) in [(58, 26), (80, 30)] {
            let screen = no_device_screen(width, height);
            assert!(screen.contains("No firmware? See"), "at {width}: {screen}");
            let address = wartui_bridge::RECOVERY_ADDRESS;
            assert!(
                screen.lines().any(|line| line.trim_matches(['"', ' ']) == address),
                "at {width}: {screen}"
            );
            assert!(!screen.contains(" more"), "nothing cut at {width}: {screen}");
        }
    }

    #[test]
    fn view_keeps_node_blocks_when_no_bridge_is_found_at_58_columns() {
        // The 3-line reason takes the HackberryPi's rows from the fleet, and leaves it some.
        let mut snapshot = quiet();
        snapshot.link_up = false;
        snapshot.link_error = Some(TransportError::NoBridgeFound.to_string());
        assert_eq!(faults(&snapshot).len(), 1, "{:?}", faults(&snapshot));
        let mut terminal = Terminal::new(TestBackend::new(58, 26)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let screen = terminal.backend().to_string();
        assert!(screen.contains("┌ N8 "), "a node block's title: {screen}");
        assert!(screen.contains("340 sightings"), "a node block's body: {screen}");
        assert!(screen.contains("No firmware? See"), "{screen}");
    }

    #[test]
    fn view_shows_takeover_as_link_down_reason_not_fault_when_usb_takes_bridge() {
        let mut snapshot = busy();
        snapshot.link_up = false;
        snapshot.link_error = Some(USB_TOOK_BRIDGE.to_owned());
        snapshot.link_cause = Some(DisconnectCause::UsbTookBridge);
        assert!(!faults(&snapshot).iter().any(|fault| fault.contains("link down")));
        assert_eq!(
            takeover_line(&snapshot).as_deref(),
            Some("  link down: the device is in use over USB; back 15 s after USB stops")
        );
        assert!(takeover_line(&snapshot).is_some_and(|line| line.chars().count() <= 80));
        let screen = rendered(&snapshot);
        assert!(screen.contains("link down: the device is in use over USB"), "{screen}");

        // Any other cause is a fault.
        snapshot.link_cause = Some(DisconnectCause::Other);
        assert_eq!(takeover_line(&snapshot), None);
        assert!(faults(&snapshot)[0].starts_with("link down: "));
    }

    #[test]
    fn view_shows_pairing_notice_as_its_own_line_not_fault_when_transport_awaits_pairing() {
        let notice = "pairing: click Connect if macOS shows a dialog for 44:C0";
        let mut snapshot = busy();
        snapshot.link_up = false;
        snapshot.link_error = Some(notice.to_owned());
        snapshot.link_cause = Some(DisconnectCause::AwaitingPairing);
        assert!(!faults(&snapshot).iter().any(|fault| fault.contains("pairing")));
        assert_eq!(waiting_line(&snapshot), Some(format!("  {notice}")));
        assert!(waiting_line(&snapshot).is_some_and(|line| line.chars().count() <= 80));
        assert_eq!(takeover_line(&snapshot), None);
        let screen = rendered(&snapshot);
        assert!(screen.contains("click Connect"), "{screen}");

        // Any other cause is a fault.
        snapshot.link_cause = Some(DisconnectCause::Other);
        assert_eq!(waiting_line(&snapshot), None);
        assert!(faults(&snapshot)[0].starts_with("link down: "));
    }

    #[test]
    fn view_shows_ready_wait_as_its_own_line_not_fault_when_subscription_is_through() {
        let notice = "waiting for 44:C0 to answer";
        let mut snapshot = busy();
        snapshot.link_up = false;
        snapshot.link_error = Some(notice.to_owned());
        snapshot.link_cause = Some(DisconnectCause::AwaitingReady);
        assert!(!faults(&snapshot).iter().any(|fault| fault.contains("waiting for")));
        assert_eq!(waiting_line(&snapshot), Some(format!("  {notice}")));
        assert!(waiting_line(&snapshot).is_some_and(|line| line.chars().count() <= 80));
        assert_eq!(takeover_line(&snapshot), None);
        let screen = rendered(&snapshot);
        assert!(screen.contains("waiting for 44:C0 to answer"), "{screen}");

        // Any other cause is a fault.
        snapshot.link_cause = Some(DisconnectCause::Other);
        assert_eq!(waiting_line(&snapshot), None);
        assert!(faults(&snapshot)[0].starts_with("link down: "));
    }

    /// Every cause a transport reports a drop with. The match fails to compile when one is added.
    fn causes() -> [DisconnectCause; 16] {
        let every = [
            DisconnectCause::Other,
            DisconnectCause::RadioFailed,
            DisconnectCause::UsbTookBridge,
            DisconnectCause::AwaitingPairing,
            DisconnectCause::AwaitingReady,
            DisconnectCause::NotBonded,
            DisconnectCause::MaybeNotBonded,
            DisconnectCause::RadioOff,
            DisconnectCause::NotAuthorized,
            DisconnectCause::LocationRefused,
            DisconnectCause::LocationOff,
            DisconnectCause::StaleBond,
            DisconnectCause::NoBond,
            DisconnectCause::PairingNotAccepted,
            DisconnectCause::NotAdvertising,
            DisconnectCause::SeveralAdvertising,
        ];
        for cause in every {
            match cause {
                DisconnectCause::Other
                | DisconnectCause::RadioFailed
                | DisconnectCause::UsbTookBridge
                | DisconnectCause::AwaitingPairing
                | DisconnectCause::AwaitingReady
                | DisconnectCause::NotBonded
                | DisconnectCause::MaybeNotBonded
                | DisconnectCause::RadioOff
                | DisconnectCause::NotAuthorized
                | DisconnectCause::LocationRefused
                | DisconnectCause::LocationOff
                | DisconnectCause::StaleBond
                | DisconnectCause::NoBond
                | DisconnectCause::PairingNotAccepted
                | DisconnectCause::NotAdvertising
                | DisconnectCause::SeveralAdvertising => {}
            }
        }
        every
    }

    #[test]
    fn view_shows_no_jargon_or_stack_words_when_link_is_down_for_any_reason_and_cause() {
        for reason in wartui_bridge::reasons::samples() {
            for cause in causes() {
                let mut snapshot = busy();
                snapshot.link_up = false;
                snapshot.link_error = Some(reason.clone());
                snapshot.link_cause = Some(cause);
                let view = view(&snapshot);
                let mut lines = fault_texts(&view);
                lines.extend(view.notes.iter().map(note_line));
                lines.extend(fault_lines(&fault_texts(&view), 80));
                for line in &lines {
                    assert_eq!(crate::text::jargon_in(line), None, "{cause:?}: {line}");
                }
                let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("test backend");
                terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
                let screen = terminal.backend().to_string();
                assert_eq!(crate::text::jargon_in(&screen), None, "{cause:?}: {screen}");
            }
        }
    }

    #[test]
    fn fault_lines_fits_every_link_down_reason_at_80_columns_when_it_stands_alone() {
        // A reason that needs more than the box's lines is cut to `+N more`; report it here
        // rather than shorten a line other front ends share.
        let mut cut = Vec::new();
        for reason in wartui_bridge::reasons::samples() {
            let fault = format!("link down: {reason}");
            let lines = fault_lines(std::slice::from_ref(&fault), 80);
            assert!(lines.iter().all(|line| line.chars().count() <= 80), "{lines:?}");
            if lines.iter().any(|line| line.trim().starts_with('+')) {
                cut.push(lines);
            }
        }
        assert_eq!(cut, Vec::<Vec<String>>::new());
    }

    #[test]
    fn view_displays_link_error_details_when_link_is_down() {
        let mut terminal = Terminal::new(TestBackend::new(120, 20)).expect("test backend");
        terminal.draw(|frame| draw(frame, &empty(), &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains("waiting for device"));
        assert!(rendered.contains("no device found"));
    }

    #[test]
    fn view_reports_gps_fault_when_receiver_is_unreadable_or_baud_rate_is_wrong() {
        let failed = with_gps(
            GpsStatus::Failed("could not read /dev/cu.gps".to_owned()),
            GpsCounters::default(),
            PositionSource::Static,
        );
        let drawn = rendered(&failed);
        assert!(drawn.contains("this PC's gps unreadable: could not read /dev/cu.gps"), "{drawn}");

        // `--gps-baud` is the answer only when the operator chose the rate.
        let mistuned = with_pinned_gps(
            GpsStatus::Searching,
            GpsCounters { sentences: 0, fixes: 0, rejected: 300 },
        );
        assert!(rendered(&mistuned).contains("wrong --gps-baud"));
    }

    #[test]
    fn view_shows_gps_reason_whole_and_plain_when_the_desktop_reader_sets_any() {
        // Each reason is plain at its source, so the fault box, header and modal show it whole.
        for reason in wartui_desktop::gps::failure_samples() {
            let failed = with_gps(
                GpsStatus::Failed(reason.clone()),
                GpsCounters::default(),
                PositionSource::Static,
            );
            let faults = faults(&failed);
            assert!(faults.contains(&format!("this PC's gps unreadable: {reason}")), "{faults:?}");
            for line in faults.iter().chain(fault_lines(&faults, 80).iter()) {
                assert_eq!(crate::text::jargon_in(line), None, "{line}");
            }
            let mut terminal = Terminal::new(TestBackend::new(80, 30)).expect("test backend");
            terminal.draw(|frame| draw(frame, &failed, &mut idle())).expect("drawing");
            let screen = terminal.backend().to_string();
            assert_eq!(crate::text::jargon_in(&screen), None, "{screen}");
        }
    }

    #[test]
    fn view_reports_unreadable_lines_without_port_or_baud_when_receiver_is_the_bridges() {
        let mut noisy = with_pinned_gps(
            GpsStatus::Searching,
            GpsCounters { sentences: 0, fixes: 0, rejected: 300 },
        );
        noisy.gps.as_mut().expect("a receiver").via_bridge = true;
        let drawn = rendered(&noisy);
        assert!(!drawn.contains("--gps-baud"), "{drawn}");
        assert!(!drawn.contains("/dev/"), "{drawn}");
        assert!(drawn.contains("300 unreadable lines and no fix from the device"), "{drawn}");
    }

    #[test]
    fn view_reports_unreadable_lines_without_blaming_baud_flag_when_baud_rate_was_auto_detected() {
        // The search settles on a rate only after valid sentences at it, so later
        // unreadable lines mean a changed receiver or a failing cable. `--gps-baud`
        // would not help.
        let noisy = with_gps(
            GpsStatus::Searching,
            GpsCounters { sentences: 0, fixes: 0, rejected: 300 },
            PositionSource::Static,
        );
        let drawn = rendered(&noisy);
        assert!(!drawn.contains("--gps-baud"), "{drawn}");
        assert!(drawn.contains("300 unreadable lines"), "{drawn}");
    }

    #[test]
    fn view_suppresses_gps_fault_line_when_no_receiver_was_found() {
        // A missing receiver is not a fault: the header names it, and the footer adds nothing.
        let none = with_gps(GpsStatus::NoReceiver, GpsCounters::default(), PositionSource::Static);
        let drawn = rendered(&none);
        assert!(!drawn.contains("gps unreadable"), "{drawn}");
        assert!(!drawn.contains("gps:"), "{drawn}");
        // A static position still keeps the unpositioned warning off screen.
        assert!(!drawn.contains("pos none"), "{drawn}");
    }

    /// A capture whose only fault is the bridge dropping frames.
    ///
    /// The other counters are cleared. The bridge's fault is pushed last, and the footer
    /// summarizes past [`max_fault_lines`], so `busy()`'s other seven faults would test
    /// the packing rather than this branch.
    fn with_bridge_drops(dropped_since_attach: u32) -> Snapshot {
        let mut snapshot = busy();
        snapshot.counters = Counters::default();
        snapshot.store.dropped = 0;
        snapshot.bridge_status.as_mut().expect("busy() has a device").dropped_since_attach =
            dropped_since_attach;
        snapshot
    }

    #[test]
    fn view_reports_bridge_drops_only_when_drops_occur_during_current_capture() {
        let screen = rendered(&with_bridge_drops(5));
        assert!(screen.contains("device dropped 5"), "{screen}");

        // `busy()`'s bridge dropped 1300 frames before this host attached.
        let screen = rendered(&busy());
        assert!(!screen.contains("device dropped"), "{screen}");
    }

    /// The footer's totals line, found by `check-ins`. A plain search for "lost" could
    /// match elsewhere on screen.
    fn totals_line(screen: &str) -> String {
        screen.lines().find(|line| line.contains("check-ins")).unwrap_or_default().to_owned()
    }

    #[test]
    fn view_shows_lost_total_when_batches_lost_is_nonzero() {
        let mut snapshot = busy();
        snapshot.counters.batches_lost = 7;
        let screen = rendered(&snapshot);
        assert!(totals_line(&screen).contains("lost 7"), "{screen}");

        // `busy()` has nothing lost, so the total is left out.
        let screen = rendered(&busy());
        assert!(!totals_line(&screen).contains("lost"), "{screen}");
    }

    #[test]
    fn view_shows_seen_check_ins_and_saved_when_drawn() {
        let mut snapshot = busy();
        snapshot.counters.frames = 9;
        snapshot.counters.observations = 5;
        snapshot.counters.heartbeats = 3;
        snapshot.counters.duplicate_batches = 2;
        let screen = rendered(&snapshot);
        let totals = totals_line(&screen);
        assert!(totals.contains("seen 5  check-ins 3  saved "), "{screen}");
        // Frames and resent batches are the link's business, not the operator's.
        for gone in ["frames", "dup", "obs", "beats"] {
            assert!(!totals.contains(gone), "{gone}: {screen}");
        }
    }

    #[test]
    fn footer_hides_buffer_full_line_when_both_counts_zero() {
        let screen = rendered(&busy());
        assert!(!screen.contains("buffer full"), "{screen}");
    }

    /// The footer's `buffer full` line, without the quotes and padding `TestBackend` adds.
    fn buffer_full_row(screen: &str) -> &str {
        let row = screen.lines().find(|l| l.contains("buffer full")).expect("a buffer full line");
        row.trim_matches('"').trim_end()
    }

    #[test]
    fn footer_displays_buffer_full_line_when_wifi_count_nonzero() {
        let mut snapshot = busy();
        snapshot.counters.wifi_refused = 12;
        let screen = rendered(&snapshot);
        // A kind with nothing turned away is left out, not shown as 0, and the line is
        // its own, not a span of the totals.
        assert_eq!(buffer_full_row(&screen), "  buffer full wifi 12", "{screen}");
    }

    #[test]
    fn footer_displays_both_kinds_when_wifi_and_ble_counts_nonzero() {
        let mut snapshot = busy();
        snapshot.counters.wifi_refused = 12;
        snapshot.counters.ble_refused = 4;
        let screen = rendered(&snapshot);
        assert_eq!(buffer_full_row(&screen), "  buffer full wifi 12  ble 4", "{screen}");
    }

    #[test]
    fn footer_separates_thousands_when_count_large() {
        // Every count is separated, as `wartui analyze` separates them.
        let mut snapshot = busy();
        snapshot.counters.observations = 12_345;
        snapshot.counters.wifi_refused = 1_234;
        let screen = rendered(&snapshot);
        assert!(totals_line(&screen).contains("seen 12,345"), "{screen}");
        assert_eq!(buffer_full_row(&screen), "  buffer full wifi 1,234", "{screen}");
    }

    #[test]
    fn footer_displays_buffer_full_line_when_only_ble_count_nonzero() {
        let mut snapshot = busy();
        snapshot.counters.ble_refused = 4;
        let screen = rendered(&snapshot);
        assert_eq!(buffer_full_row(&screen), "  buffer full ble 4", "{screen}");
    }

    #[test]
    fn footer_keeps_buffer_full_line_when_notice_shown() {
        // The notice takes the totals line. The buffer full counts have their own line,
        // so they stay.
        let mut snapshot = busy();
        snapshot.counters.wifi_refused = 12;
        snapshot.counters.ble_refused = 4;
        let mut ui = idle();
        ui.say("a notice".to_owned(), &snapshot);
        let mut terminal = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let screen = terminal.backend().to_string();
        assert!(screen.contains("a notice"), "{screen}");
        assert!(!screen.contains("stored 800"), "the notice replaced the totals: {screen}");
        assert_eq!(buffer_full_row(&screen), "  buffer full wifi 12  ble 4", "{screen}");
    }

    /// A capture whose only fault is that the bridge restarted underneath it.
    fn with_restart(reset_cause: ResetCause) -> Snapshot {
        let mut snapshot = busy();
        snapshot.counters = Counters::default();
        snapshot.store.dropped = 0;
        snapshot.bridge_status.as_mut().expect("busy() has a device").dropped_since_attach = 0;
        let bridge = snapshot.bridge.as_mut().expect("busy() has a device");
        bridge.reset_cause = reset_cause;
        snapshot
    }

    #[test]
    fn view_reports_bridge_reboot_when_reset_cause_is_watchdog() {
        let screen = rendered(&with_restart(ResetCause::Watchdog));
        assert!(screen.contains("watchdog"), "{screen}");

        // Every capture starts with a powered-on device. Matched on the full phrase,
        // because nodes have their own `rebooted` state.
        let screen = rendered(&with_restart(ResetCause::PowerOn));
        assert!(!screen.contains("device rebooted"), "{screen}");
    }

    /// A capture with no fault of its own, for the node faults to stand alone in.
    fn quiet() -> Snapshot {
        with_restart(ResetCause::PowerOn)
    }

    #[test]
    fn footer_reports_node_restart_when_cause_is_fault() {
        let mut snapshot = quiet();
        snapshot.nodes[2].state.fault_restart = Some(ResetCause::Brownout);
        snapshot.nodes[2].state.fault_restarts = 1;
        let screen = rendered(&snapshot);
        // `busy` is a carrier-14, and byte 0x86 is B2, `N9`.
        assert!(screen.contains("N9 restarted: brownout"), "{screen}");
        assert!(!screen.contains("(×"), "{screen}");

        snapshot.nodes[2].state.fault_restarts = 3;
        assert_eq!(faults(&snapshot), ["N9 restarted: brownout (×3)"]);
    }

    #[test]
    fn footer_reports_no_node_fault_when_fleet_clean() {
        assert!(faults(&quiet()).is_empty(), "{:?}", faults(&quiet()));
        let screen = rendered(&quiet());
        assert!(!screen.contains("restarted:"), "{screen}");
    }

    /// [`quiet`] with the bridge reporting the fan at `pct` and `rpm`.
    fn with_fan(pct: u8, rpm: Option<u16>) -> Snapshot {
        let mut snapshot = quiet();
        let duty = FanDuty::new(pct).expect("in range");
        if let Some(status) = &mut snapshot.bridge_status {
            status.fan = Some(FanStats { duty, rpm });
        }
        snapshot
    }

    #[test]
    fn footer_reports_fan_stopped_when_duty_is_set_and_tach_reads_zero() {
        assert_eq!(faults(&with_fan(40, Some(0))), ["fan stopped at 40%: unplugged or stalled"]);
        assert_eq!(faults(&with_fan(20, Some(0))), ["fan stopped at 20%: unplugged or stalled"]);
    }

    #[test]
    fn footer_reports_no_fan_fault_when_fan_turns_or_is_unread_or_below_turning_duty() {
        // Turning; not read yet since the bridge booted; and duties the fan may stop at.
        for snapshot in [
            with_fan(40, Some(1830)),
            with_fan(40, None),
            with_fan(0, Some(0)),
            with_fan(10, Some(0)),
            with_fan(19, Some(0)),
        ] {
            assert!(faults(&snapshot).is_empty(), "{:?}", faults(&snapshot));
        }
        // No carrier.
        assert!(faults(&quiet()).is_empty());
    }

    #[test]
    fn footer_reports_no_fan_fault_when_link_is_down() {
        let mut snapshot = with_fan(40, Some(0));
        snapshot.link_up = false;
        assert!(faults(&snapshot).is_empty(), "{:?}", faults(&snapshot));
    }

    #[test]
    fn footer_warns_channels_unswept_when_bridge_reports_them_unreachable() {
        let mut snapshot = quiet();
        snapshot.pool = Some(ChannelPool::Us);
        snapshot.unreachable = ChannelSet::from_run(IndexRun::new(14, 38));
        assert_eq!(
            faults(&snapshot),
            ["channels US: 36-165 not scanned, no node can tune to them"]
        );
        let mut terminal = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(
            rendered.contains("36-165 not scanned, no node can tune to them"),
            "got {rendered}"
        );
    }

    #[test]
    fn footer_omits_unswept_warning_when_every_channel_is_in_a_share() {
        assert!(faults(&quiet()).is_empty(), "{:?}", faults(&quiet()));
    }

    /// A capture whose link reached a bridge on `version` and read it only for its frozen core.
    fn reached_unread(version: Version) -> Snapshot {
        let mut snapshot = quiet();
        snapshot.bridge = None;
        snapshot.link_up = false;
        snapshot.link_error = None;
        snapshot.incompatible = Some(BridgeCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
            image: None,
            version,
            trial: Trial::Settled,
            uptime_ms: 400,
            standing: Standing::of(version, BRIDGE_VERSION, false),
        });
        snapshot
    }

    /// A bridge a major behind this build's, as a later host reads one: this tree's major is
    /// the lowest, so the standing is set by hand.
    fn reached_older() -> Snapshot {
        let mut snapshot = reached_unread(BRIDGE_VERSION);
        if let Some(core) = &mut snapshot.incompatible {
            core.version = Version::new(0, 0, 9);
            core.standing = Standing::Apart { older: End::Bridge };
        }
        snapshot
    }

    /// The incompatible device's line for `snapshot`, and the fault box's lines at 58 columns
    /// behind a second fault.
    fn incompatible_at_58(mut snapshot: Snapshot) -> (String, Vec<String>) {
        snapshot.store.dropped = 7;
        let faults = faults(&snapshot);
        assert!(faults[0].contains("wartui"), "first: {faults:?}");
        assert!(!faults.iter().any(|fault| fault.starts_with("link down")), "{faults:?}");
        (faults[0].clone(), fault_lines(&faults, 58))
    }

    #[test]
    fn fault_lines_show_incompatible_bridge_first_when_bridge_is_older() {
        let (line, lines) = incompatible_at_58(reached_older());
        assert!(line.starts_with("run `wartui update-device`:"), "{line}");
        assert!(line.contains(&format!("0.0.9 is older than wartui {BRIDGE_VERSION}")), "{line}");
        assert!(lines.iter().all(|l| l.chars().count() <= 58), "{lines:?}");
        assert!(rejoined(&lines).starts_with(&line), "whole, and first: {lines:?}");
    }

    #[test]
    fn fault_lines_show_incompatible_bridge_first_when_host_is_older() {
        let newer = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        let (line, lines) = incompatible_at_58(reached_unread(newer));
        assert!(line.starts_with("update wartui:"), "{line}");
        assert!(line.contains(&format!("{newer} is newer than wartui {BRIDGE_VERSION}")), "{line}");
        assert!(lines.iter().all(|l| l.chars().count() <= 58), "{lines:?}");
        assert!(rejoined(&lines).starts_with(&line), "whole, and first: {lines:?}");
    }

    #[test]
    fn fault_lines_show_incompatible_bridge_first_when_bridge_is_another_build() {
        let (line, lines) = incompatible_at_58(reached_unread(BRIDGE_VERSION));
        assert!(
            line.starts_with("run `wartui update-device` to put this build's firmware"),
            "{line}"
        );
        assert!(line.contains("different builds of one version"), "{line}");
        assert!(lines.iter().all(|l| l.chars().count() <= 58), "{lines:?}");
        assert!(rejoined(&lines).starts_with(&line), "whole, and first: {lines:?}");
    }

    /// The footer's rows of `snapshot` drawn at 58×26, and whether the big counts kept their row.
    fn footer_at_58(snapshot: &Snapshot) -> (Vec<String>, bool) {
        let mut terminal = Terminal::new(TestBackend::new(58, 26)).expect("test backend");
        terminal.draw(|frame| draw(frame, snapshot, &mut idle())).expect("drawing");
        let screen = terminal.backend().to_string();
        let lines: Vec<String> = screen.lines().map(|l| l.trim_matches('"').to_owned()).collect();
        let counts = lines.iter().any(|l| l.contains("unique APs") && l.contains("unique BLE"));
        let footer = lines.iter().skip_while(|l| !l.contains(" q quit")).cloned().collect();
        (footer, counts)
    }

    #[test]
    fn footer_shows_each_incompatible_wording_whole_when_screen_is_58_by_26() {
        let newer = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        for snapshot in [reached_older(), reached_unread(newer), reached_unread(BRIDGE_VERSION)] {
            let (footer, counts) = footer_at_58(&snapshot);
            assert!(counts, "the big counts keep their row: {footer:?}");
            let line = &faults(&snapshot)[0];
            let shown: String = footer.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
            assert!(shown.contains(line.as_str()), "{line}\n{footer:#?}");
        }
    }

    #[test]
    fn footer_shows_minor_apart_note_whole_when_screen_is_58_by_26() {
        let newer = Version::new(BRIDGE_VERSION.major, BRIDGE_VERSION.minor + 1, 0);
        let older = Version::new(BRIDGE_VERSION.major, BRIDGE_VERSION.minor.saturating_sub(1), 0);
        for (version, says) in [(newer, "update wartui"), (older, "update-device")] {
            let mut snapshot = quiet();
            snapshot.bridge.as_mut().expect("a device").version = version;
            let note = note(&snapshot, |note| matches!(note, Note::BridgeMinorApart { .. }));
            if version.minor == BRIDGE_VERSION.minor {
                // Minor 0 has no minor below it.
                assert_eq!(note, None);
                continue;
            }
            let note = note.expect("the note");
            assert!(note.trim_start().starts_with(says), "leads with the fix: {note}");
            assert!(note.chars().count() <= 58, "{note}");
            assert!(faults(&snapshot).is_empty(), "no fault: {:?}", faults(&snapshot));
            let (footer, counts) = footer_at_58(&snapshot);
            assert!(counts, "the big counts keep their row: {footer:?}");
            assert!(footer.iter().any(|l| l.trim_end() == note), "{note}\n{footer:#?}");
        }
    }

    /// The row of `screen` that names a phone source, without the quotes and padding
    /// `TestBackend` adds.
    fn source_row(screen: &str) -> Option<String> {
        screen
            .lines()
            .find(|line| line.contains("phone "))
            .map(|line| line.trim_matches('"').trim_end().to_owned())
    }

    #[test]
    fn footer_shows_source_states_when_capture_has_host_sources() {
        let snapshot = with_sources();
        let mut terminal = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let screen = terminal.backend().to_string();
        let row = source_row(&screen).expect("the source line");
        assert_eq!(row, "  phone Wi-Fi 1,204 · phone Bluetooth not allowed", "{screen}");
        // What the source calls itself is never shown.
        assert!(!screen.contains("wlan9"), "{screen}");
        // Under the totals, which count its sightings too.
        let lines: Vec<&str> = screen.lines().collect();
        let at = lines.iter().position(|l| l.contains("phone Wi-Fi")).expect("the line");
        assert!(lines[at - 1].contains("check-ins"), "{screen}");
        // Each in its tone: green while it runs, yellow while it should and does not.
        let y = u16::try_from(at).expect("a row");
        let buffer = terminal.backend().buffer();
        let x_of = |word: &str| u16::try_from(row.find(word).expect("the word")).expect("a column");
        assert_eq!(buffer[(x_of("1,204"), y)].fg, Color::Green);
        assert_eq!(buffer[(x_of("not allowed"), y)].fg, Color::Yellow);
    }

    #[test]
    fn footer_names_radio_once_when_source_radio_is_off() {
        let mut snapshot = with_sources();
        snapshot.sources[1].state = SourceState::RadioOff;
        let row = source_row(&rendered(&snapshot)).expect("the source line");
        assert_eq!(row, "  phone Wi-Fi 1,204 · phone Bluetooth radio off");
    }

    #[test]
    fn footer_counts_source_and_says_6_ghz_off_in_yellow_when_its_6_ghz_is_off() {
        let mut snapshot = with_sources();
        snapshot.sources[0].state = SourceState::SixGhzOff;
        let row = source_row(&rendered(&snapshot)).expect("the source line");
        assert_eq!(row, "  phone Wi-Fi 1,204, 6 GHz off · phone Bluetooth not allowed");
        assert_eq!(source_color(SourceState::SixGhzOff), Some(Color::Yellow));
    }

    #[test]
    fn footer_shows_no_source_line_when_only_fleet_scans() {
        let screen = rendered(&busy());
        assert_eq!(source_row(&screen), None, "{screen}");
        for name in ["Wi-Fi", "Bluetooth", "simulated", "Pager"] {
            assert!(!screen.contains(name), "{name}: {screen}");
        }
    }
}
