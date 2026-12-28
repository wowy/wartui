//! The border is green only while a device's link is up and rows have a position, and
//! red otherwise. A glance at it says whether the capture is working.
//!
//! The first line names the link the run uses, `over usb` or `over bluetooth`, apart from
//! `bluetooth` alone, which is the node that scans Bluetooth. Over Bluetooth it adds the link's
//! MTU from the device's latest `Status`, since less than the C6's 247 is a slower link. It does
//! not say the link is encrypted and bonded: the device serves no other, so a `Status` that
//! arrived says so. Over USB it adds a bonded Bluetooth host connected to the C6, which waits
//! while USB holds the device: that is why a phone goes unserved.
//!
//! The line is not wrapped, so it stays short of an 80-column terminal's 78, fan reading included.
//!
//! The second line starts with what the device's planner scans, because the device decides it and
//! keeps it with no host attached: the run asks for it, and only the device's report says it took.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use wartui_app::view::{FanShown, HostShown, Planning, ReceiverSummary, ScanShown, View};

use super::format::elapsed;

/// Draw the header box into `area`.
pub(super) fn draw_header(frame: &mut Frame<'_>, area: Rect, view: &View) {
    let host = host(view.link.host);
    let (link, border_color) = if let Some(bridge) = &view.bridge {
        let state = if view.link.up { "connected" } else { "not connected" };
        (
            format!("device {} v{} — {host}, {state}", bridge.mac_tail, bridge.firmware),
            if view.link.up && view.position.located { Color::Green } else { Color::Red },
        )
    } else if view.link.host == HostShown::None {
        (host, if view.position.located { Color::Green } else { Color::Red })
    } else {
        (format!("waiting for device — {host}"), Color::Red)
    };

    // The link-down reason goes in the fault box, which wraps. Here a narrow
    // terminal would clip it.
    let mut first = vec![Span::raw(link)];
    if let Some(fan) = fan(view.fan) {
        first.push(Span::raw(format!("  {fan}")));
    }

    // No channels before the device's first `Status`, and a placeholder for the scan.
    let mut second: Vec<Span> =
        view.fleet.pool.map(|pool| Span::raw(format!("channels {pool}  "))).into_iter().collect();
    second.extend(scan(&view.fleet.scan));
    second.push(Span::raw("  "));
    second.extend([
        planning(view.fleet.planning),
        Span::raw(format!("  session {}  ", elapsed(view.now_ms - view.started_at_ms))),
    ]);
    second.extend(position(view));

    let body = vec![Line::from(first), Line::from(second)];
    frame.render_widget(
        Paragraph::new(body).block(
            Block::bordered().title(" wartui ").border_style(border_color).title_style(Color::Gray),
        ),
        area,
    );
}

/// The host link the run uses, and what the device's latest `Status` says of it while the link is
/// up.
///
/// | Shown | Meaning |
/// |---|---|
/// | `over usb` | the run reaches the device over USB |
/// | `over usb; Bluetooth waits` | a host the device would serve is connected to the C6, and USB holds the device |
/// | `over bluetooth` | over Bluetooth, before the device has reported the link |
/// | `over bluetooth, MTU 247` | the link as the device last reported it |
/// | `no device` | the capture has none |
///
/// A central the device would not serve, one with no bond or no encryption, is not waiting for
/// USB: the C6 drops it. `wartui status` names it.
fn host(host: HostShown) -> String {
    match host {
        HostShown::Usb { bluetooth_waits: true } => "over usb; Bluetooth waits".to_owned(),
        HostShown::Usb { bluetooth_waits: false } => "over usb".to_owned(),
        HostShown::Bluetooth { mtu: None } => "over bluetooth".to_owned(),
        HostShown::Bluetooth { mtu: Some(mtu) } => format!("over bluetooth, MTU {mtu}"),
        HostShown::None => NO_DEVICE.to_owned(),
    }
}

/// What the header calls a capture with no device.
const NO_DEVICE: &str = "no device";

/// The device's lid fan: `fan 40% 1830 rpm`, or `fan 40%` with no tach reading.
fn fan(fan: Option<FanShown>) -> Option<String> {
    let fan = fan?;
    Some(match fan.rpm {
        Some(rpm) => format!("fan {}% {rpm} rpm", fan.duty_pct),
        None => format!("fan {}%", fan.duty_pct),
    })
}

/// What the device's planner scans.
///
/// | Shown | Color | Meaning |
/// |---|---|---|
/// | `scan —` | gray | the device has not reported yet |
/// | `scan stopped` | yellow | every node idles; the run starts the scan when the device answers |
/// | `scan wifi` | plain | every node sniffs Wi-Fi |
/// | `scan wifi + bt` | plain | and a node holds the Bluetooth scan |
/// | `scan wifi + bt waiting for a second node` | yellow hint | Bluetooth asked for, no node picked |
fn scan(scan: &ScanShown) -> Vec<Span<'static>> {
    match scan {
        ScanShown::Unknown => vec![Span::styled("scan —", Style::new().fg(Color::DarkGray))],
        ScanShown::Stopped => {
            vec![Span::styled("scan stopped", Style::new().fg(Color::Yellow))]
        }
        ScanShown::Wifi => vec![Span::raw("scan wifi")],
        ScanShown::WifiBluetooth { node: Some(_) } => vec![Span::raw("scan wifi + bt")],
        // The device keeps a lone node on Wi-Fi, so Bluetooth waits for a second to join.
        ScanShown::WifiBluetooth { node: None } => vec![
            Span::raw("scan wifi + bt "),
            Span::styled(SECOND_NODE, Style::new().fg(Color::Yellow)),
        ],
    }
}

/// The header's hint while Bluetooth is asked for and no node holds it.
const SECOND_NODE: &str = "waiting for a second node";

/// Planner status: `N of M` nodes holding a share of the device's plan, or why none does.
///
/// | Shown | Color | Meaning |
/// |---|---|---|
/// | `N of M` | green | `N` of the `M` nodes heard hold a share |
/// | `N alive, none usable` | red | heartbeating, but none assignable |
/// | `waiting for nodes` | yellow | none heard yet, normal at startup |
/// | `no nodes` | plain | the capture has no device |
/// | `2 need update` | red | heartbeating on another major or minor, nothing drivable |
/// | `all nodes silent` | red | every node heard has stopped heartbeating |
///
/// Nodes on another major or minor read `1 needs update` or `2 need update` (older),
/// `1 newer firmware` (newer), or `3 undrivable` for both.
fn planning(planning: Planning) -> Span<'static> {
    let (text, color) = match planning {
        Planning::NoDevice => ("no nodes".to_owned(), Color::Reset),
        Planning::Shares { held, of } => (format!("{held} of {of}"), Color::Green),
        Planning::NoneUsable { alive } => (format!("{alive} alive, none usable"), Color::Red),
        Planning::WaitingForNodes => ("waiting for nodes".to_owned(), Color::Yellow),
        Planning::NeedUpdate { nodes: 1 } => ("1 needs update".to_owned(), Color::Red),
        Planning::NeedUpdate { nodes } => (format!("{nodes} need update"), Color::Red),
        Planning::HostBehind { nodes } => (format!("{nodes} newer firmware"), Color::Red),
        Planning::Undrivable { nodes } => (format!("{nodes} undrivable"), Color::Red),
        Planning::AllSilent => ("all nodes silent".to_owned(), Color::Red),
    };
    Span::styled(text, Style::new().fg(color))
}

/// The header's no-position warning, then the receiver's state.
fn position(view: &View) -> Vec<Span<'static>> {
    let fix = if view.position.located {
        Span::default()
    } else {
        Span::styled(
            "pos none — these observations cannot be uploaded",
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        )
    };
    let mut spans = vec![fix];
    if let Some(receiver) = &view.receiver {
        spans.push(receiver_span(&receiver.summary));
    }
    spans
}

/// The receiver's state: `gps ok` while it supplies positions, otherwise why not.
///
/// A GPS that stops supplying positions is otherwise easy to miss, because rows keep
/// arriving with the fallback position. The note stays up until it is fixed.
///
/// `gps no receiver` when neither the host nor the device has one. Every P4 reads a GPS port,
/// so its absence is worth a word.
fn receiver_span(summary: &ReceiverSummary) -> Span<'static> {
    let text = match summary {
        ReceiverSummary::Failed { reason } => format!("  gps: {reason}"),
        ReceiverSummary::Positioning { satellites } => {
            let sats = satellites.map_or_else(String::new, |n| format!(", {n} sats"));
            return Span::styled(format!("gps ok{sats}"), Style::new().fg(Color::Green));
        }
        ReceiverSummary::Connecting => "  gps connecting".to_owned(),
        // The port and rate show because the operator is watching the search try
        // each rate their receiver might use.
        ReceiverSummary::Scanning { port, baud } => format!("  gps scanning {port} @{baud}"),
        ReceiverSummary::Searching => "  gps searching".to_owned(),
        ReceiverSummary::StaleFix => "  gps fix is stale".to_owned(),
        ReceiverSummary::NoReceiver => "  gps no receiver".to_owned(),
    };
    Span::styled(text, Style::new().fg(Color::Yellow))
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use wartui_app::settings::Settings;
    use wartui_app::view::SourceRow;
    use wartui_core::engine::Snapshot;
    use wartui_core::gps::{GpsCounters, GpsStatus};
    use wartui_core::position::PositionSource;
    use wartui_core::record::{SourceId, SourceKind, SourceRadio};
    use wartui_core::source::SourceState;
    use wartui_proto::ble::ATT_MTU;
    use wartui_proto::bus::{NodeBoard, Slot};
    use wartui_proto::fan::{FanDuty, FanStats};
    use wartui_proto::fleet::ScanMode;
    use wartui_proto::link::{BluetoothStatus, Central, HostOwner};
    use wartui_proto::plan::ChannelPool;

    use super::*;
    use crate::config::Link;
    use crate::tui::draw;
    use crate::tui::fixtures::*;

    #[test]
    fn view_displays_pos_none_indicator_when_capture_lacks_position_fix() {
        let mut positioned = Terminal::new(TestBackend::new(150, 20)).expect("test backend");
        positioned.draw(|frame| draw(frame, &busy(), &mut idle())).expect("drawing");
        assert!(!positioned.backend().to_string().contains("pos none"));

        let mut without = Terminal::new(TestBackend::new(150, 20)).expect("test backend");
        without.draw(|frame| draw(frame, &empty(), &mut idle())).expect("drawing");
        assert!(without.backend().to_string().contains("pos none"));
    }

    #[test]
    fn header_displays_pool_name_when_rendering_active_channel_pool() {
        // The header is the only place the pool is named. It spells each one as the
        // manual does.
        let mut snapshot = busy();
        snapshot.pool = Some(ChannelPool::Us);
        assert!(rendered(&snapshot).contains("channels US"));

        snapshot.pool = Some(ChannelPool::Eu);
        assert!(rendered(&snapshot).contains("channels EU"));

        snapshot.pool = Some(ChannelPool::All);
        assert!(rendered(&snapshot).contains("channels All"));
    }

    #[test]
    fn header_omits_pool_when_bridge_has_reported_none() {
        let mut snapshot = busy();
        snapshot.pool = None;
        let screen = rendered(&snapshot);
        for pool in ["US", "EU", "All"] {
            assert!(!screen.contains(&format!("channels {pool}")), "{screen}");
        }
    }

    /// The text of the header's scan spans, and the color of the last.
    fn scan_shown(snapshot: &Snapshot) -> (String, Option<Color>) {
        let spans = scan(&view(snapshot).fleet.scan);
        let text = spans.iter().map(|span| span.content.as_ref()).collect();
        (text, spans.last().and_then(|span| span.style.fg))
    }

    #[test]
    fn header_shows_scan_wifi_when_bridge_scans_wifi() {
        let snapshot = Snapshot { scan: Some(ScanMode::Wifi), ..busy() };
        assert_eq!(scan_shown(&snapshot), ("scan wifi".to_owned(), None));
        let screen = rendered(&snapshot);
        assert!(screen.contains("channels All  scan wifi  "), "{screen}");
        assert!(!screen.contains("+ bt"), "{screen}");
    }

    #[test]
    fn header_shows_scan_wifi_and_bt_when_bridge_gives_a_node_bluetooth() {
        let mut snapshot = on_board(NodeBoard::Carrier14);
        snapshot.scan = Some(ScanMode::WifiBluetooth);
        snapshot.ble_slot = Slot::from_u8(6);
        assert_eq!(scan_shown(&snapshot), ("scan wifi + bt".to_owned(), None));
        let screen = rendered(&snapshot);
        assert!(screen.contains("scan wifi + bt"), "{screen}");
        assert!(!screen.contains(SECOND_NODE), "{screen}");
    }

    #[test]
    fn header_hints_at_second_node_when_bluetooth_is_wanted_and_no_node_is_picked() {
        let snapshot = Snapshot { scan: Some(ScanMode::WifiBluetooth), ble_slot: None, ..busy() };
        let shown = scan_shown(&snapshot);
        assert_eq!(
            shown,
            ("scan wifi + bt waiting for a second node".to_owned(), Some(Color::Yellow))
        );
        let screen = rendered(&snapshot);
        assert!(screen.contains("scan wifi + bt waiting for a second node"), "{screen}");
    }

    #[test]
    fn header_shows_scan_stopped_in_yellow_when_bridge_reports_stopped() {
        let snapshot = Snapshot { scan: Some(ScanMode::Stopped), ..busy() };
        assert_eq!(scan_shown(&snapshot), ("scan stopped".to_owned(), Some(Color::Yellow)));
        assert!(rendered(&snapshot).contains("scan stopped"), "{}", rendered(&snapshot));
    }

    #[test]
    fn header_shows_scan_placeholder_when_bridge_has_not_reported() {
        let snapshot = Snapshot { scan: None, pool: None, ..busy() };
        assert_eq!(scan_shown(&snapshot), ("scan —".to_owned(), Some(Color::DarkGray)));
        assert!(rendered(&snapshot).contains("scan —"), "{}", rendered(&snapshot));
    }

    #[test]
    fn view_explains_gps_status_when_receiver_is_searching_or_stale() {
        let searching =
            with_gps(GpsStatus::Searching, GpsCounters::default(), PositionSource::Static);
        assert!(rendered(&searching).contains("gps searching"));

        let stale = with_gps(
            GpsStatus::Fixed { satellites: Some(8) },
            GpsCounters::default(),
            PositionSource::Static,
        );
        assert!(rendered(&stale).contains("gps fix is stale"));
    }

    #[test]
    fn view_displays_satellite_count_when_gps_fix_is_active() {
        let fixed = with_gps(
            GpsStatus::Fixed { satellites: Some(8) },
            GpsCounters { sentences: 400, fixes: 200, rejected: 1 },
            PositionSource::Gps,
        );
        let screen = rendered(&fixed);
        assert!(!screen.contains("pos none"), "{screen}");
        assert!(screen.contains("gps ok, 8 sats"), "{screen}");
    }

    #[test]
    fn view_omits_gps_status_when_no_receiver_is_read() {
        // `--no-gps`, or a run with no bridge and no search: there is nothing to report on.
        // The key help names `g gps` on every screen.
        assert!(!rendered(&busy()).replace("g gps", "").contains("gps"));
    }

    #[test]
    fn view_displays_no_receiver_when_neither_host_nor_bridge_has_one() {
        let none = with_gps(GpsStatus::NoReceiver, GpsCounters::default(), PositionSource::Static);
        assert!(rendered(&none).contains("gps no receiver"));
    }

    #[test]
    fn view_displays_failure_message_when_receiver_disconnects_mid_capture() {
        // The seconds after the receiver is unplugged. Rows still carry its fix, but
        // the port is gone.
        let unplugged = with_gps(
            GpsStatus::Failed("could not read /dev/cu.gps".to_owned()),
            GpsCounters { sentences: 400, fixes: 200, rejected: 0 },
            PositionSource::Gps,
        );
        let screen = rendered(&unplugged);
        assert!(screen.contains("gps: could not read /dev/cu.gps"), "{screen}");
        assert!(!screen.contains("gps ok"), "{screen}");
    }

    #[test]
    fn view_displays_port_and_baud_rate_when_gps_ladder_is_scanning() {
        let scanning = with_gps(
            GpsStatus::Scanning { port: "/dev/ttyUSB0".to_owned(), baud: 38_400 },
            GpsCounters::default(),
            PositionSource::Static,
        );
        assert!(rendered(&scanning).contains("gps scanning /dev/ttyUSB0 @38400"));
    }

    #[test]
    fn view_warns_no_drivable_nodes_when_no_node_is_assignable() {
        // Every node heartbeating, none assignable, so there is nothing to partition.
        let mut snapshot = busy();
        snapshot.nodes = vec![node(0x21, 0, false), node(0x22, 0, false), node(0x23, 0, false)];
        snapshot.alive = 3;
        snapshot.assignable = 0;

        let mut terminal = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("3 alive, none usable"), "got {rendered}");
        assert!(!rendered.contains("all nodes silent"), "they are all heartbeating");
    }

    #[test]
    fn view_names_undrivable_nodes_when_only_nodes_heard_run_another_minor() {
        // Heartbeating, so not silent, though none of them is alive to this host.
        let mut snapshot = busy();
        snapshot.nodes = vec![outdated(0x21), outdated(0x22)];
        snapshot.alive = 0;
        snapshot.assignable = 0;
        snapshot.needs_update = 2;

        let mut terminal = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("2 need update"), "got {rendered}");
        assert!(!rendered.contains("all nodes silent"), "they are heartbeating: {rendered}");
    }

    #[test]
    fn view_displays_planner_status_when_rendering_header() {
        let mut empty = busy();
        empty.nodes.clear();
        empty.alive = 0;
        empty.assignable = 0;
        let mut waiting = Terminal::new(TestBackend::new(150, 20)).expect("test backend");
        waiting.draw(|frame| draw(frame, &empty, &mut idle())).expect("drawing");
        assert!(waiting.backend().to_string().contains("waiting for nodes"));

        let mut snapshot = busy();
        for node in &mut snapshot.nodes {
            node.share = node.share.or_else(|| assigned(0x84).share);
        }
        snapshot.nodes[1].share = None;
        let mut terminal = Terminal::new(TestBackend::new(150, 20)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        assert!(terminal.backend().to_string().contains("4 of 5"));

        // A lone node holds the whole pool. The header says nothing extra about it.
        let mut lone = busy();
        for node in &mut lone.nodes[1..] {
            node.share = None;
        }
        let mut terminal = Terminal::new(TestBackend::new(150, 20)).expect("test backend");
        terminal.draw(|frame| draw(frame, &lone, &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("1 of 5"));
        assert!(!rendered.contains("rotating"));
    }

    /// The color of the header's top-left border corner.
    fn header_border(snapshot: &Snapshot) -> Option<Color> {
        let mut terminal = Terminal::new(TestBackend::new(150, 20)).expect("test backend");
        terminal.draw(|frame| draw(frame, snapshot, &mut idle())).expect("drawing");
        terminal.backend().buffer()[(0, 0)].style().fg
    }

    #[test]
    fn header_border_is_red_when_link_is_down_with_position_held() {
        let mut snapshot = busy();
        assert!(snapshot.bridge.is_some() && snapshot.position.is_located());
        assert_eq!(header_border(&snapshot), Some(Color::Green), "the baseline");

        snapshot.link_up = false;
        assert_eq!(header_border(&snapshot), Some(Color::Red));
    }

    /// `busy()` with the bridge reporting `fan`.
    fn with_fan(fan: Option<FanStats>) -> Snapshot {
        let mut snapshot = busy();
        if let Some(status) = &mut snapshot.bridge_status {
            status.fan = fan;
        }
        snapshot
    }

    #[test]
    fn header_shows_fan_duty_and_speed_when_bridge_reports_a_reading() {
        let duty = FanDuty::new(40).expect("in range");
        let snapshot = with_fan(Some(FanStats { duty, rpm: Some(1830) }));
        assert_eq!(fan(view(&snapshot).fan).as_deref(), Some("fan 40% 1830 rpm"));
        assert!(rendered(&snapshot).contains("fan 40% 1830 rpm"));
    }

    #[test]
    fn header_shows_fan_duty_alone_when_bridge_has_no_reading_yet() {
        let duty = FanDuty::new(40).expect("in range");
        let snapshot = with_fan(Some(FanStats { duty, rpm: None }));
        assert_eq!(fan(view(&snapshot).fan).as_deref(), Some("fan 40%"));
    }

    #[test]
    fn header_omits_fan_when_link_is_down() {
        let duty = FanDuty::new(40).expect("in range");
        let mut snapshot = with_fan(Some(FanStats { duty, rpm: Some(1830) }));
        snapshot.link_up = false;
        assert_eq!(fan(view(&snapshot).fan), None);
        assert!(!rendered(&snapshot).contains("fan "));
    }

    #[test]
    fn header_omits_fan_when_bridge_has_no_carrier() {
        let snapshot = with_fan(None);
        assert_eq!(fan(view(&snapshot).fan), None);
        assert!(!rendered(&snapshot).contains("fan "));
    }

    /// `busy()` with the bridge reporting `bluetooth`.
    fn with_bluetooth(bluetooth: BluetoothStatus) -> Snapshot {
        let mut snapshot = busy();
        if let Some(status) = &mut snapshot.bridge_status {
            status.bluetooth = bluetooth;
        }
        snapshot
    }

    /// A bonded host on an encrypted link, at `mtu`.
    fn central(mtu: u16) -> Central {
        Central { encrypted: true, bonded: true, mtu, phy: 2, interval_us: 30_000 }
    }

    #[test]
    fn header_names_usb_host_when_run_is_over_usb() {
        assert!(rendered(&busy()).contains("— over usb, connected"));
    }

    #[test]
    fn header_shows_bluetooth_link_when_run_is_over_bluetooth() {
        let snapshot = with_bluetooth(BluetoothStatus {
            owner: HostOwner::Bluetooth,
            central: Some(central(ATT_MTU)),
            ..BluetoothStatus::default()
        });
        let settings = Settings::default().over(Link::Bluetooth);
        let mut terminal = Terminal::new(TestBackend::new(150, 20)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle_with(settings))).expect("drawing");
        let screen = terminal.backend().to_string();
        assert!(screen.contains("— over bluetooth, MTU 247, connected"), "{screen}");
    }

    #[test]
    fn header_keeps_link_state_and_fan_when_terminal_is_80_columns() {
        // The line is not wrapped, so each host text must leave the rest on screen.
        let duty = FanDuty::new(40).expect("in range");
        let mut snapshot = with_fan(Some(FanStats { duty, rpm: Some(1830) }));
        for (link, owner) in [(Link::Bluetooth, HostOwner::Bluetooth), (Link::Usb, HostOwner::Usb)]
        {
            if let Some(status) = &mut snapshot.bridge_status {
                status.bluetooth = BluetoothStatus {
                    owner,
                    central: Some(central(ATT_MTU)),
                    ..Default::default()
                };
            }
            let settings = Settings::default().over(link);
            let mut terminal = Terminal::new(TestBackend::new(80, 20)).expect("test backend");
            terminal
                .draw(|frame| draw(frame, &snapshot, &mut idle_with(settings)))
                .expect("drawing");
            let screen = terminal.backend().to_string();
            assert!(screen.contains(", connected  fan 40% 1830 rpm"), "{screen}");
        }
    }

    #[test]
    fn view_never_says_jargon_when_drawn_with_or_without_a_device() {
        let down = Snapshot { link_up: false, ..busy() };
        let sources = with_sources();
        for snapshot in
            [busy(), empty(), fleet_of(3), awaiting_fix(), with_bridge_sky(4), down, sources]
        {
            let screen = rendered(&snapshot);
            assert_eq!(crate::text::jargon_in(&screen), None, "{screen}");
        }
        let kinds = [SourceKind::Fleet, SourceKind::Pager, SourceKind::Phone, SourceKind::Sim];
        let states = [
            SourceState::Off,
            SourceState::Running,
            SourceState::SixGhzOff,
            SourceState::Waiting,
            SourceState::RadioOff,
            SourceState::Refused,
            SourceState::Absent,
            SourceState::Silent,
        ];
        for kind in kinds {
            for radio in [SourceRadio::Wifi, SourceRadio::Bluetooth, SourceRadio::Cellular] {
                for state in states {
                    let row = SourceRow {
                        id: SourceId(2),
                        kind,
                        radio,
                        state,
                        recorded: 1_204,
                        lost: 0,
                        has_bluetooth: false,
                    };
                    let text = crate::tui::footer::source_text(&row);
                    assert_eq!(crate::text::jargon_in(&text), None, "{text}");
                }
            }
        }
        let planning = [
            Planning::NoDevice,
            Planning::Shares { held: 2, of: 3 },
            Planning::NoneUsable { alive: 2 },
            Planning::WaitingForNodes,
            Planning::NeedUpdate { nodes: 1 },
            Planning::NeedUpdate { nodes: 2 },
            Planning::HostBehind { nodes: 3 },
            Planning::Undrivable { nodes: 3 },
            Planning::AllSilent,
        ];
        for planning in planning {
            let span = super::planning(planning);
            assert_eq!(crate::text::jargon_in(&span.content), None, "{planning:?}");
        }
        assert_eq!(host(HostShown::None), "no device");
        assert_eq!(super::planning(Planning::HostBehind { nodes: 3 }).content, "3 newer firmware");
        assert!(rendered(&busy()).contains("device "), "the header names the device");
    }

    #[test]
    fn header_names_bluetooth_host_alone_when_bridge_has_not_reported() {
        let mut snapshot = busy();
        snapshot.bridge_status = None;
        assert_eq!(host(View::of(&snapshot, Link::Bluetooth).link.host), "over bluetooth");
        assert_eq!(host(View::of(&empty(), Link::Bluetooth).link.host), "over bluetooth");
        assert!(rendered(&empty()).contains("waiting for device — over usb"));
    }

    #[test]
    fn header_shows_waiting_bluetooth_host_when_usb_holds_bridge() {
        let snapshot = with_bluetooth(BluetoothStatus {
            owner: HostOwner::Usb,
            central: Some(central(ATT_MTU)),
            ..BluetoothStatus::default()
        });
        assert_eq!(host(View::of(&snapshot, Link::Usb).link.host), "over usb; Bluetooth waits");
        assert!(rendered(&snapshot).contains("over usb; Bluetooth waits, connected"));
    }

    #[test]
    fn header_omits_bluetooth_host_when_bridge_would_not_serve_it() {
        // The C6 drops a central with no bond, so it is not waiting for USB.
        let snapshot = with_bluetooth(BluetoothStatus {
            owner: HostOwner::Usb,
            central: Some(Central { bonded: false, ..central(ATT_MTU) }),
            ..BluetoothStatus::default()
        });
        assert_eq!(host(View::of(&snapshot, Link::Usb).link.host), "over usb");
    }

    #[test]
    fn header_omits_bluetooth_link_when_link_is_down() {
        // The last report describes a host that may have gone.
        let mut snapshot = with_bluetooth(BluetoothStatus {
            owner: HostOwner::Bluetooth,
            central: Some(central(ATT_MTU)),
            ..BluetoothStatus::default()
        });
        snapshot.link_up = false;
        assert_eq!(host(View::of(&snapshot, Link::Bluetooth).link.host), "over bluetooth");
        assert_eq!(host(View::of(&snapshot, Link::Usb).link.host), "over usb");
    }

    #[test]
    fn planning_reports_waiting_in_yellow_when_no_node_has_been_seen() {
        let mut snapshot = busy();
        snapshot.nodes.clear();
        snapshot.alive = 0;
        snapshot.assignable = 0;
        let span = planning(view(&snapshot).fleet.planning);
        assert_eq!(span.content, "waiting for nodes");
        assert_eq!(span.style.fg, Some(Color::Yellow));
    }

    #[test]
    fn planning_reports_silence_in_red_when_seen_nodes_stop_heartbeating() {
        let mut snapshot = busy();
        for node in &mut snapshot.nodes {
            node.share = None;
        }
        assert!(!snapshot.nodes.is_empty());
        snapshot.alive = 0;
        snapshot.assignable = 0;
        let span = planning(view(&snapshot).fleet.planning);
        assert_eq!(span.content, "all nodes silent");
        assert_eq!(span.style.fg, Some(Color::Red));
    }
}
