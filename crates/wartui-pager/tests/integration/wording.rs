//! The Pager's words call the board a device and name none of its parts: no text it words for the
//! operator says "bridge", "CH343", "carrier" or the chip `C5`, or a state named for them. None
//! holds a stack's own words or a remedy only a desktop has (`wartui_bridge::reasons`). Over
//! Bluetooth, none names what owns the Pager's adapter, a protocol's parts, or a desktop's command.

use std::time::Duration;

use crate::common::{
    self, BOARDS, LONG_REASON, POISON, SIZES, every_fault, every_note, every_pair_failure,
    every_pair_step, fleet_of, heard, longest_view, no_device, on_usb, paired, searching, view,
    with_sky, with_sources,
};
use wartui_app::capture::Deleted;
use wartui_app::follow::Outcome;
use wartui_app::ops::{NotReady, PairFailure};
use wartui_app::session::MissingSource;
use wartui_app::settings::form::{Lock, Row};
use wartui_app::settings::{
    PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen, PagerWifiMode,
};
use wartui_app::territory::step::KeepOutcome;
use wartui_app::territory::{AnswerError, FetchError};
use wartui_app::upload::SiteError;
use wartui_app::view::{
    Fault, LinkFault, LinkFaultKind, NodeStatus, Note, Planning, RateShown, ReceiverPort,
    ReceiverStatus, ReceiverSummary, ReceiverView, SourceRow, View,
};
use wartui_bridge::pipe::RadioErrorKind;
use wartui_bridge::reasons::{self, desktop_words_in, stack_words_in};
use wartui_bridge::{DisconnectCause, TransportError};
use wartui_core::engine::{NO_CARRIER, StopReason, WriteFailure, power_cycled_text};
use wartui_core::record::{HostLink, SourceId, SourceKind, SourceRadio};
use wartui_core::source::SourceState;
use wartui_core::space::{RESERVE, WARN};
use wartui_core::territory::TerritoryError;
use wartui_core::trail::TrailPoint;
use wartui_pager::fonts::Fonts;
use wartui_pager::keep;
use wartui_pager::map::World;
use wartui_pager::screen::{self, Item};
use wartui_pager::territory::{Failure, Said};
use wartui_pager::ui::{
    Borrow, HomeItem, HomeLink, MapOf, MapScreen, PairPage, Screen, Seen, Tone, UiState, home_items,
};
use wartui_pager::wording;
use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::link::{BRIDGE_VERSION, End, PowerOutcome, Standing};
use wartui_proto::plan::{ChannelSet, index_of};
use wartui_proto::reset::ResetCause;

/// Words for the Bluetooth link's parts, and a desktop's answers, that only a developer reads.
const PARTS: [&str; 14] = [
    "btusb",
    "blue5",
    "hci",
    "bond",
    "usbfs",
    "kernel",
    "adapter",
    "interface",
    ":1.0",
    "uci",
    "wartui bluetooth",
    "--",
    "this pc",
    "dialog",
];

/// [`assert_plain`], for the Bluetooth link's text.
fn assert_plain_bluetooth(text: &str) {
    assert_plain(text);
    let lower = text.to_lowercase();
    for word in PARTS {
        assert!(!lower.contains(word), "{word}: {text}");
    }
}

/// Fails when `text` says a word an everyday screen never says: the board's parts, the states
/// named for them, the chip `C5` as a word of its own, a stack's words, or a desktop's remedy. A
/// `:` joins a word, so an address's octet is never read as the chip.
fn assert_plain(text: &str) {
    let lower = text.to_lowercase();
    for word in ["bridge", "ch343", "carrier", "host behind", "off bus", "store dropped"] {
        assert!(!lower.contains(word), "{word}: {text}");
    }
    let joined = |c: char| c.is_alphanumeric() || c == ':' || c == '_';
    assert!(!text.split(|c: char| !joined(c)).any(|word| word == "C5"), "C5: {text}");
    assert_eq!(stack_words_in(text), None, "{text}");
    assert_eq!(desktop_words_in(text), None, "{text}");
}

/// Every cause a transport gives a link's end.
const EVERY_CAUSE: [DisconnectCause; 16] = [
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

/// Every kind of a running capture's link fault.
const EVERY_KIND: [LinkFaultKind; 13] = [
    LinkFaultKind::NotBonded,
    LinkFaultKind::MaybeNotBonded,
    LinkFaultKind::RadioFailed,
    LinkFaultKind::RadioOff,
    LinkFaultKind::NotAuthorized,
    LinkFaultKind::LocationRefused,
    LinkFaultKind::LocationOff,
    LinkFaultKind::StaleBond,
    LinkFaultKind::NoBond,
    LinkFaultKind::PairingNotAccepted,
    LinkFaultKind::NotAdvertising,
    LinkFaultKind::SeveralAdvertising,
    LinkFaultKind::Other,
];

#[test]
fn wording_is_plain_when_any_transport_line_ends_the_link_under_any_cause() {
    for reason in reasons::samples() {
        for cause in EVERY_CAUSE {
            for why in [
                NotReady::Down { reason: reason.clone(), cause },
                NotReady::Retried { reason: reason.clone(), cause },
            ] {
                assert_plain(&wording::not_ready(&why));
            }
        }
        for kind in EVERY_KIND {
            let text = wording::fault(&Fault::LinkDown(LinkFault { kind, detail: reason.clone() }));
            assert!(text.starts_with("link down: "), "{text}");
            assert_plain(&text);
        }
    }
}

#[test]
fn wording_shows_transport_line_as_it_is_when_pager_has_no_words_of_its_own() {
    // The transport's lines are plain, so one that names no desktop remedy reaches the screen whole.
    assert_eq!(
        LONG_REASON,
        TransportError::AmbiguousName {
            spec: "C4".to_owned(),
            boards: "02:00:5E:10:96:C4, 02:00:5E:10:44:C4".to_owned(),
        }
        .to_string()
    );
    for reason in
        [reasons::USB_DROPPED.to_owned(), reasons::connect_failed("9D:6C"), LONG_REASON.to_owned()]
    {
        let cause = DisconnectCause::Other;
        assert_eq!(wording::not_ready(&NotReady::Down { reason: reason.clone(), cause }), reason);
        let link = LinkFault { kind: LinkFaultKind::Other, detail: reason.clone() };
        assert_eq!(wording::fault(&Fault::LinkDown(link)), format!("link down: {reason}"));
    }
}

#[test]
fn wording_gives_pagers_words_when_transport_line_names_a_desktop_remedy() {
    let port = "/dev/ttyACM0";
    let cases = [
        (TransportError::NoBridgeFound.to_string(), wording::NO_BRIDGE),
        (reasons::silent(port, 6), wording::NO_ANSWER),
        (TransportError::Forbidden { port: port.to_owned() }.to_string(), wording::USB_REFUSED),
        (reasons::LIST_FAILED.to_owned(), wording::USB_NOT_LISTED),
        (reasons::NO_ADAPTER.to_owned(), wording::ADAPTER_ABSENT),
        (
            TransportError::AmbiguousBridge { boards: port.to_owned() }.to_string(),
            wording::CANNOT_CONNECT,
        ),
        (
            TransportError::NotBonded { bridge: "9D:6C".to_owned() }.to_string(),
            wording::CANNOT_CONNECT,
        ),
    ];
    let cause = DisconnectCause::Other;
    for (reason, said) in cases {
        assert!(desktop_words_in(&reason).is_some(), "{reason}");
        assert_eq!(wording::not_ready(&NotReady::Retried { reason: reason.clone(), cause }), said);
        let link = LinkFault { kind: LinkFaultKind::Other, detail: reason.clone() };
        assert_eq!(wording::fault(&Fault::LinkDown(link)), format!("link down: {said}"));
    }
    // The radio's lines are worded by the cause each stands for.
    let not_responding = NotReady::Down { reason: reasons::RADIO_NOT_RESPONDING.to_owned(), cause };
    assert_eq!(
        wording::not_ready(&not_responding),
        "the Pager's Bluetooth failed; if it stays, press B and start again"
    );
    let forgot =
        LinkFault { kind: LinkFaultKind::Other, detail: reasons::DEVICE_FORGOT.to_owned() };
    assert_eq!(
        wording::fault(&Fault::LinkDown(forgot)),
        "link down: the device is not paired with this Pager: pick Pair device on Home"
    );
}

#[test]
fn wording_never_says_jargon_when_given_any_fault() {
    let causes = [
        ResetCause::PowerOn,
        ResetCause::Software,
        ResetCause::Watchdog,
        ResetCause::Lockup,
        ResetCause::Brownout,
        ResetCause::External,
        ResetCause::Unknown,
    ];
    let restarts = causes.map(|cause| Fault::BridgeRestarted { cause });
    for fault in every_fault().iter().chain(&restarts) {
        assert_plain(&wording::fault(fault));
    }
}

/// `channels` as a set.
fn deaf_on(channels: &[u8]) -> ChannelSet {
    let mut set = ChannelSet::empty();
    for &channel in channels {
        set.insert(index_of(channel).expect("in the table"));
    }
    set
}

#[test]
fn wording_names_node_channels_and_remedy_when_node_is_deaf() {
    let still = Fault::StillDeaf { node: "N10".to_owned(), channels: vec![48], recalibrated: true };
    assert_eq!(
        wording::fault(&still),
        "N10 still deaf on 48 after recalibrating: power-cycle it from its node screen"
    );
    let kept =
        Fault::StillDeaf { node: "N12".to_owned(), channels: vec![48, 64], recalibrated: false };
    assert_eq!(wording::fault(&kept), "N12 deaf on 48, 64: power-cycle it from its node screen");
    let was = Note::DeafRecalibrated { node: "N10".to_owned(), channels: vec![48] };
    assert_eq!(wording::note(&was), "N10 was deaf on 48; recalibrated");
}

#[test]
fn wording_says_when_bluetooth_returns_when_usb_takes_the_device() {
    let taken = wording::note(&Note::UsbHoldsBridge);
    assert_eq!(taken, "link down: the device is in use over USB; back 15 s after USB stops");
    assert_plain(&taken);
}

#[test]
fn wording_names_cause_and_rows_when_writes_fail() {
    let said = |rows, failure| wording::fault(&Fault::WriteFailed { rows, failure });
    assert_eq!(said(1_204, WriteFailure::Full), "disk full: 1,204 rows not saved");
    assert_eq!(said(1_204, WriteFailure::Other), "write failed: 1,204 rows not saved");
    assert_eq!(said(1, WriteFailure::Full), "disk full: 1 row not saved");
}

#[test]
fn wording_gives_figures_short_of_the_reserve_when_space_runs_out() {
    let note = |free| wording::note(&Note::LowSpace { free, reserve: RESERVE });
    assert_eq!(note(812 << 20), "disk 812 MB free: the capture stops at 256 MB");
    assert_eq!(note(WARN - 1), "disk 1023 MB free: the capture stops at 256 MB");
    let low = StopReason::LowSpace { free: RESERVE - 1 };
    assert_eq!(wording::capture_stopped(low), "stopped: disk nearly full, 255 MB free");
    assert_eq!(wording::capture_stopped(StopReason::DiskFull), "stopped: disk full");
    let refused = wording::no_space(96 << 20);
    assert_eq!(refused, "not enough space: 96 MB free, a capture needs 256 MB to start");
    for said in
        [wording::capture_stopped(low), wording::capture_stopped(StopReason::DiskFull), refused]
    {
        assert_plain(&said);
    }
}

#[test]
fn wording_says_no_device_when_capture_has_none() {
    let view = View::of(&fleet_of(0, NodeBoard::NoCarrier), HostLink::None);
    for said in [wording::link(&view), wording::header_link(&view), wording::host(view.link.host)] {
        assert_eq!(said, "no device", "nothing is waited for");
    }
}

#[test]
fn wording_names_the_settings_row_when_a_start_with_no_device_lacks_its_source() {
    let fonts = Fonts::load().expect("the atlas");
    let (wifi, bluetooth) = (wording::WIFI_ROW, wording::BLUETOOTH_ROW);
    let cases = [
        (wording::no_source(MissingSource::WifiOrCell), vec![wifi], vec![bluetooth]),
        (wording::no_source(MissingSource::Bluetooth), vec![bluetooth], vec![wifi]),
        (wording::NO_SOURCES, vec![wifi, bluetooth], vec![]),
    ];
    for (said, named, unnamed) in cases {
        assert_plain_bluetooth(said);
        assert_eq!(wording::ascii(said), said, "the atlas's characters alone");
        let (_, todo) = said.split_once(": turn on ").expect("what to do");
        assert!(todo.ends_with(" in Settings"), "{said}");
        assert!(named.iter().all(|row| todo.contains(row)), "{said}");
        assert!(!unnamed.iter().any(|row| said.contains(row)), "{said}");
        // Whole on Home, with no page of its own.
        let page = screen::home_notice_page(&fonts, HomeLink::None, said, Tone::Fault);
        assert_eq!(page, None, "{said}");
    }
}

#[test]
fn wording_says_what_the_sources_scan_when_capture_has_no_device() {
    let running = SourceState::Running;
    let wifi = common::without_device(running, None);
    let both = common::without_device(running, Some(running));
    assert_eq!(wording::scan_shown(&no_device(&wifi)), "scan wifi");
    assert_eq!(wording::scan_shown(&no_device(&both)), "scan wifi + bt");
    let waiting = no_device(&common::awaiting_fix(both));
    assert_eq!(wording::scan_shown(&waiting), "scan waits for a GPS fix");
    assert_plain(&wording::scan_shown(&waiting));
    // Beside a device, what it reports.
    let fleet = view(&fleet_of(1, NodeBoard::NoCarrier));
    assert_eq!(wording::scan_shown(&fleet), wording::scan(&fleet.fleet.scan));
}

#[test]
fn wording_never_says_jargon_when_given_any_note() {
    for note in every_note() {
        assert_plain(&wording::note(&note));
    }
    let host_older = wartui_app::view::Note::BridgeMinorApart {
        bridge: BRIDGE_VERSION,
        host: BRIDGE_VERSION,
        older: End::Host,
    };
    assert_plain(&wording::note(&host_older));
}

#[test]
fn wording_never_says_jargon_when_given_any_standing() {
    let standings = [
        Standing::Same,
        Standing::Fewer { older: End::Bridge },
        Standing::Fewer { older: End::Host },
        Standing::Apart { older: End::Bridge },
        Standing::Apart { older: End::Host },
        Standing::OtherBuild,
    ];
    for standing in standings {
        assert_plain(&wording::incompatible(BRIDGE_VERSION, BRIDGE_VERSION, standing));
    }
}

#[test]
fn wording_never_says_jargon_when_the_wait_for_ready_ends() {
    let cause = DisconnectCause::Other;
    let reasons = [
        NotReady::Down { reason: TransportError::NoBridgeFound.to_string(), cause },
        NotReady::Retried { reason: TransportError::NoBridgeFound.to_string(), cause },
        NotReady::Closed,
        NotReady::SilentAfterPairing,
        NotReady::PairingRanOut,
    ];
    for why in &reasons {
        assert_plain(&wording::not_ready(why));
    }
    for text in [wording::CONNECTING, wording::NO_BRIDGE, wording::NOT_CONNECTED] {
        assert_plain(text);
    }
    assert_plain(&wording::held_port("/dev/ttyACM0"));
}

#[test]
fn wording_never_says_jargon_when_given_any_settings_row_or_lock() {
    let rows = [
        Row::Pool,
        Row::Planner,
        Row::SparseNodes,
        Row::Fan,
        Row::WardriveEsp,
        Row::SdLog,
        Row::SdSpeed,
        Row::RememberBridge,
        Row::WaitForFix,
        Row::GpsRate,
    ];
    for row in rows {
        assert_plain(wording::row(row));
    }
    assert_plain(wording::SCREEN_ROW);
    for screen in PagerScreen::ALL {
        assert_plain(wording::pager_screen(screen));
    }
    assert_plain(wording::WIFI_ROW);
    for mode in PagerWifiMode::ALL {
        assert_plain(wording::wifi_mode(mode));
    }
    assert_plain(wording::BLUETOOTH_ROW);
    for on in [true, false] {
        assert_plain(wording::on_off(on));
    }
    let locks = [Lock::NoBridge, Lock::NoFan, Lock::EvenDeal, Lock::NoSlot];
    for lock in locks {
        assert_plain(wording::lock(lock));
    }
}

#[test]
fn wording_never_says_jargon_when_given_any_node_status_or_planning() {
    let statuses = [
        NodeStatus::NeedsUpdate,
        NodeStatus::HostBehind,
        NodeStatus::Starting,
        NodeStatus::NoHeartbeat,
        NodeStatus::OffBus,
        NodeStatus::RadioOff,
        NodeStatus::Stale,
        NodeStatus::Deaf { channels: deaf_on(&[48, 64]) },
        NodeStatus::Rebooted { times: 2 },
        NodeStatus::Alive,
    ];
    for status in statuses {
        assert_plain(&wording::status(status));
    }
    assert_eq!(
        wording::status(NodeStatus::Deaf { channels: deaf_on(&[48, 64]) }),
        "deaf on 48, 64"
    );
    let plannings = [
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
    for planning in plannings {
        assert_plain(&wording::planning(planning));
    }
    assert_eq!(wording::status(NodeStatus::HostBehind), "newer firmware");
    assert_eq!(wording::status(NodeStatus::OffBus), "not found");
    assert_eq!(wording::status(NodeStatus::RadioOff), "radio off");
}

#[test]
fn wording_never_says_jargon_when_given_any_source_in_any_state() {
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
    let row = |kind, radio, state| SourceRow {
        id: SourceId(2),
        kind,
        radio,
        state,
        recorded: 1_204,
        lost: 0,
        has_bluetooth: false,
    };
    for kind in kinds {
        for radio in [SourceRadio::Wifi, SourceRadio::Bluetooth, SourceRadio::Cellular] {
            for state in states {
                let row = row(kind, radio, state);
                for line in [wording::source_line(&row), wording::source_total(&row).0] {
                    assert_plain(&line);
                    assert_eq!(wording::ascii(&line), line, "the atlas has every character");
                }
            }
        }
    }
    let line = |radio, state| wording::source_line(&row(SourceKind::Pager, radio, state));
    assert_eq!(line(SourceRadio::Wifi, SourceState::Running), "Pager Wi-Fi 1,204");
    assert_eq!(line(SourceRadio::Wifi, SourceState::SixGhzOff), "Pager Wi-Fi 1,204, 6 GHz off");
    assert_eq!(line(SourceRadio::Bluetooth, SourceState::Refused), "Pager Bluetooth not allowed");
    assert_eq!(line(SourceRadio::Cellular, SourceState::Running), "Pager cell 1,204");
    assert_eq!(line(SourceRadio::Cellular, SourceState::RadioOff), "Pager cell radio off");
    // The radio is named once.
    assert_eq!(line(SourceRadio::Bluetooth, SourceState::RadioOff), "Pager Bluetooth radio off");

    // A stopped capture's: the count always, and why no more when it ended kept from scanning.
    let total = |state, recorded| {
        let row = SourceRow { recorded, ..row(SourceKind::Pager, SourceRadio::Wifi, state) };
        wording::source_total(&row)
    };
    for state in [SourceState::Running, SourceState::Waiting, SourceState::Silent, SourceState::Off]
    {
        assert_eq!(total(state, 1_204), ("Pager Wi-Fi 1,204 sightings".to_owned(), false));
    }
    assert_eq!(total(SourceState::Running, 1).0, "Pager Wi-Fi 1 sighting");
    for (state, why) in [
        (SourceState::Refused, "not allowed"),
        (SourceState::RadioOff, "radio off"),
        (SourceState::Absent, "no radio"),
        (SourceState::SixGhzOff, "6 GHz off"),
    ] {
        assert_eq!(total(state, 0), (format!("Pager Wi-Fi 0 sightings, {why}"), true));
    }
}

#[test]
fn wording_gives_hours_minutes_and_seconds_when_a_capture_has_run() {
    for (seconds, shown) in
        [(0, "0:00:00"), (59, "0:00:59"), (2_537, "0:42:17"), (360_000, "100:00:00")]
    {
        assert_eq!(wording::elapsed(seconds), shown);
    }
}

#[test]
fn wording_never_says_jargon_when_a_power_cycle_is_answered() {
    let outcomes = [
        PowerOutcome::Done,
        PowerOutcome::NoCarrier,
        PowerOutcome::NotDriven,
        PowerOutcome::Failed,
    ];
    let slot = Slot::new(1, 6).expect("B7");
    for board in NodeBoard::ALL {
        for outcome in outcomes {
            assert_plain(&power_cycled_text(board, slot, outcome));
        }
    }
    assert_plain(NO_CARRIER);
    assert_plain(wording::NOT_CONNECTED);
}

/// Every text item on `screen`, drawn over `view`.
fn drawn_texts(screen: Screen, view: &View, fonts: &Fonts) -> Vec<String> {
    let frame = screen::draw(&UiState::at(screen), Some(view), fonts);
    frame
        .items
        .into_iter()
        .filter_map(|item| match item {
            Item::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn screens_never_say_jargon_when_drawn_with_their_hints() {
    let fonts = Fonts::load().expect("the atlas");
    let mut views: Vec<View> = BOARDS
        .iter()
        .flat_map(|&board| SIZES.iter().map(move |&n| view(&fleet_of(n, board))))
        .collect();
    views.extend([longest_view(), view(&with_sources())]);
    for view in &views {
        let index = view.nodes.first().map_or(0, |node| node.slot.index);
        let slot = Slot::from_u8(index).expect("a slot");
        let screens = [
            Screen::Home { cursor: HomeItem::Start },
            Screen::Connecting,
            Screen::Readying(Borrow::Bluetooth),
            Screen::Readying(Borrow::Settings),
            Screen::Returning(Borrow::Bluetooth),
            Screen::Returning(Borrow::Settings),
            Screen::Pairing(PairPage::default()),
            Screen::Fleet { selected: index },
            Screen::Node { index },
            Screen::PowerCycle { index, slot, label: "N1".to_owned() },
            Screen::Menu { cursor: 0 },
            Screen::Gps,
            Screen::Faults { scroll: 0 },
            Screen::ConfirmStop,
            Screen::ConfirmExit { left: 0 },
            Screen::ConfirmExit { left: 3 },
            Screen::Map(Box::new(MapScreen::live(None))),
            Screen::ReadingCaptures { cursor: 0, ticket: 1, said: None },
        ];
        for screen in screens {
            for text in drawn_texts(screen, view, &fonts) {
                assert_plain(&text);
            }
        }
    }
}

/// The receiver of `snapshot`'s view.
fn receiver(snapshot: &wartui_core::engine::Snapshot) -> ReceiverView {
    view(snapshot).receiver.expect("a receiver")
}

#[test]
fn receiver_wording_names_the_receiver_when_it_has_a_fix_or_looks_for_one() {
    let (fixed, usb_fixed) = (receiver(&with_sky(9)), receiver(&on_usb(with_sky(9))));
    let looks = receiver(&searching(with_sky(9)));
    let usb_looks = receiver(&on_usb(searching(with_sky(9))));
    for (receiver, summary, status, port) in [
        (&fixed, "gps ok, 8 sats on device", "3D fix (DGPS) on device", "port device"),
        (
            &usb_fixed,
            "gps ok, 8 sats on /dev/ttyUSB0",
            "3D fix (DGPS) on /dev/ttyUSB0",
            "port /dev/ttyUSB0 @ 115200",
        ),
        (&looks, "gps searching on device", "searching on device", "port device"),
        (
            &usb_looks,
            "gps searching on /dev/ttyUSB0",
            "searching on /dev/ttyUSB0",
            "port /dev/ttyUSB0 @ 115200",
        ),
    ] {
        assert_eq!(wording::receiver_summary(receiver), summary);
        assert_eq!(wording::receiver_status_on(Some(receiver)), status);
        assert_eq!(wording::receiver_port(Some(receiver)), port);
        assert_plain(&format!("{summary} {status} {port}"));
        // The port is on a row of its own there.
        assert!(!wording::receiver_status(Some(receiver)).contains(" on "), "{status}");
    }
    let silent = ReceiverView {
        status: match fixed.status {
            ReceiverStatus::Reading { fix, .. } => {
                ReceiverStatus::Reading { fix, silent_secs: Some(7) }
            }
            other => panic!("{other:?}"),
        },
        ..fixed
    };
    assert_eq!(
        wording::receiver_status_on(Some(&silent)),
        "3D fix (DGPS) on device, silent 7 s",
        "the silence is the receiver's"
    );
}

#[test]
fn receiver_wording_names_no_receiver_again_when_its_state_names_a_port_or_has_none() {
    let port = || "/dev/ttyUSB0".to_owned();
    let usb = receiver(&on_usb(with_sky(9)));
    let reason = "/dev/ttyUSB0: no longer attached".to_owned();
    for (summary, status) in [
        (
            ReceiverSummary::Failed { reason: reason.clone() },
            ReceiverStatus::Failed { reason: reason.clone() },
        ),
        (ReceiverSummary::Connecting, ReceiverStatus::Connecting),
        (
            ReceiverSummary::Scanning { port: port(), baud: 9_600 },
            ReceiverStatus::Scanning { port: port(), baud: 9_600 },
        ),
        (ReceiverSummary::NoReceiver, ReceiverStatus::NoReceiver),
    ] {
        let named = ReceiverView { summary, status, ..usb.clone() };
        let unsettled = ReceiverView { port: ReceiverPort::Unsettled, ..named.clone() };
        assert_eq!(wording::receiver_summary(&named), wording::receiver_summary(&unsettled));
        let status = wording::receiver_status_on(Some(&named));
        assert_eq!(status, wording::receiver_status(Some(&named)));
        assert_eq!(wording::receiver_port(Some(&unsettled)), "port -");
    }
    let stale = ReceiverView { summary: ReceiverSummary::StaleFix, ..usb };
    assert_eq!(wording::receiver_summary(&stale), "gps fix is stale");
    assert_eq!(wording::receiver_status_on(None), "off");
    assert_eq!(wording::receiver_port(None), "port -");
}

#[test]
fn receiver_rate_names_rate_and_asked_rate_when_receiver_runs_short() {
    let cases = [
        (Some(RateShown { measured: Some(5), asked: None }), "rate 5 Hz"),
        (Some(RateShown { measured: Some(1), asked: Some(5) }), "rate 1 Hz, asked 5 Hz"),
        (Some(RateShown { measured: None, asked: None }), "rate -"),
        (None, "rate -"),
    ];
    for (rate, said) in cases {
        let text = wording::receiver_rate(rate);
        assert_eq!(text, said);
        assert_plain(&text);
    }
}

#[test]
fn bluetooth_wording_never_says_jargon_when_it_is_any_fixed_text() {
    let fixed = [
        wording::ADAPTER_TITLE,
        wording::ADAPTER_READYING,
        wording::ADAPTER_RETURNING,
        wording::ADAPTER_ABSENT,
        wording::ADAPTER_BUSY,
        wording::ADAPTER_NOT_TAKEN,
        wording::ADAPTER_LEFT,
        wording::PINEAPD_LEFT,
        wording::ADAPTER_SETTING_LEFT,
        wording::ADAPTER_SLOW,
        wording::PINEAPD_BANDS_LEFT,
        wording::SETTINGS_TITLE,
        wording::SETTINGS_READYING,
        wording::SETTINGS_RETURNING,
        wording::SETTINGS_BUSY,
        wording::SETTINGS_NOT_READY,
        wording::SETTINGS_SLOW,
        wording::CONNECTING_BLUETOOTH,
        wording::PAIR_TITLE,
        wording::PAIR_AGAIN,
        wording::PAIR_HINT,
        wording::PAIR_ENDED_HINT,
        wording::PAIR_AGAIN_HINT,
        wording::HOME_TITLE,
        wording::HOME_HINT,
        wording::HOME_LINK_HINT,
        wording::HOME_START_HINT,
    ];
    for text in fixed {
        assert_plain_bluetooth(text);
    }
    for (link, bluetooth) in home_modes() {
        for &item in home_items(link) {
            assert_plain_bluetooth(wording::home_item(item, link, bluetooth));
        }
    }
    assert_eq!(
        wording::LINK_UNSAVED,
        "this link choice lasts only until you exit: it could not be saved"
    );
    assert_plain_bluetooth(wording::LINK_UNSAVED);
}

#[test]
fn pairing_wording_is_plain_when_given_any_step() {
    let words = every_pair_step().iter().map(wording::pair_step).collect::<Vec<_>>();
    for text in &words {
        assert_plain_bluetooth(text);
    }
    assert_eq!(
        words,
        [
            "forgetting the pairing with 9D:6C...",
            "no pairing with 9D:6C to forget",
            "checking the pairing with 9D:6C...",
            "waiting for the device to answer...",
            "the device reports: updating the radio to the bundled image (40%)",
            "the device has forgotten this Pager: pairing again...",
            "pairing with 9D:6C...",
            "9D:6C was not reached: trying once more...",
        ]
    );
}

#[test]
fn pairing_wording_is_plain_when_given_any_result() {
    assert_eq!(wording::paired(&paired(false)), "paired with 9D:6C");
    assert_eq!(wording::paired(&paired(true)), "already paired with 9D:6C");
    for failure in every_pair_failure() {
        let text = wording::pair_failure(&failure);
        assert_plain_bluetooth(&text);
        let said = match failure {
            PairFailure::NotFound(TransportError::NotFound { bridge: Some(_), .. }) => {
                "9D:6C was not heard over Bluetooth: check it is powered and near"
            }
            PairFailure::NotFound(TransportError::NotFound { .. }) => {
                "no device heard over Bluetooth: check it is powered and near"
            }
            PairFailure::NotFound(TransportError::SeveralAdvertising { .. }) => {
                "several devices are near: power off the others"
            }
            PairFailure::NotKept { .. } => "power-cycle the device and pair within 2 minutes",
            PairFailure::Unserved { .. } => "forgotten the pairing",
            PairFailure::NotFound(_)
            | PairFailure::NotListed(_)
            | PairFailure::Unavailable(_)
            | PairFailure::Stack(_)
            | PairFailure::CouldNotPair { .. } => "try again",
            PairFailure::Unproved { .. } => continue,
        };
        assert!(text.contains(said), "{said} in {text}");
    }
}

/// Each cause a Bluetooth link ends for, its kind in a running capture, the transport's own text,
/// and what the Pager says of it.
fn bluetooth_ends() -> Vec<(DisconnectCause, LinkFaultKind, String, &'static str)> {
    let bridge = || "9D:6C".to_owned();
    let pair = "pick Pair device on Home";
    let none_near = TransportError::NotFound { bridge: Some(bridge()), secs: 12 };
    let several = TransportError::SeveralAdvertising { bridges: "9D:6C, 44:C0".to_owned() };
    let off = "the radio is off: turn it on in this PC's settings".to_owned();
    vec![
        (
            DisconnectCause::NotBonded,
            LinkFaultKind::NotBonded,
            TransportError::NotBonded { bridge: bridge() }.to_string(),
            pair,
        ),
        (
            DisconnectCause::MaybeNotBonded,
            LinkFaultKind::MaybeNotBonded,
            TransportError::MaybeNotBonded { bridge: bridge() }.to_string(),
            pair,
        ),
        (
            DisconnectCause::StaleBond,
            LinkFaultKind::StaleBond,
            "this PC holds a bond the device does not".to_owned(),
            pair,
        ),
        (
            DisconnectCause::NoBond,
            LinkFaultKind::NoBond,
            "could not connect to 9D:6C: no bond for the device".to_owned(),
            pair,
        ),
        (
            DisconnectCause::PairingNotAccepted,
            LinkFaultKind::PairingNotAccepted,
            wartui_bridge::reasons::PAIRING_NOT_ACCEPTED.to_owned(),
            pair,
        ),
        (
            DisconnectCause::NotAdvertising,
            LinkFaultKind::NotAdvertising,
            none_near.to_string(),
            "no device heard over Bluetooth: check it is powered and near",
        ),
        (
            DisconnectCause::SeveralAdvertising,
            LinkFaultKind::SeveralAdvertising,
            several.to_string(),
            "several devices are near: power off the others",
        ),
        (
            DisconnectCause::RadioOff,
            LinkFaultKind::RadioOff,
            off.clone(),
            "the Pager's Bluetooth is off",
        ),
        (
            DisconnectCause::NotAuthorized,
            LinkFaultKind::NotAuthorized,
            off,
            "the Pager's Bluetooth is off",
        ),
        (
            DisconnectCause::LocationRefused,
            LinkFaultKind::LocationRefused,
            wartui_bridge::reasons::LOCATION_REFUSED.to_owned(),
            "the Pager's Bluetooth failed",
        ),
        (
            DisconnectCause::LocationOff,
            LinkFaultKind::LocationOff,
            wartui_bridge::reasons::LOCATION_OFF.to_owned(),
            "the Pager's Bluetooth failed",
        ),
        (
            DisconnectCause::RadioFailed,
            LinkFaultKind::RadioFailed,
            wartui_bridge::reasons::RADIO_NOT_RESPONDING.to_owned(),
            "the Pager's Bluetooth failed; if it stays, ",
        ),
        // Shown as the transport words it.
        (
            DisconnectCause::Other,
            LinkFaultKind::Other,
            wartui_bridge::reasons::BLUETOOTH_DROPPED.to_owned(),
            wartui_bridge::reasons::BLUETOOTH_DROPPED,
        ),
    ]
}

#[test]
fn bluetooth_wording_names_the_pagers_answer_when_the_link_is_down() {
    for (cause, kind, reason, said) in bluetooth_ends() {
        for why in [
            NotReady::Down { reason: reason.clone(), cause },
            NotReady::Retried { reason: reason.clone(), cause },
        ] {
            let text = wording::not_ready(&why);
            assert_plain_bluetooth(&text);
            assert!(text.contains(said) && !text.contains("USB"), "{cause:?}: {text}");
        }
        let fault = Fault::LinkDown(LinkFault { kind, detail: reason });
        let text = wording::fault(&fault);
        assert_plain_bluetooth(&text);
        assert!(text.starts_with("link down: ") && text.contains(said), "{kind:?}: {text}");
    }
}

#[test]
fn bluetooth_wording_says_to_start_again_when_the_radio_died_in_a_capture() {
    let detail = wartui_bridge::reasons::RADIO_NOT_RESPONDING.to_owned();
    let fault = Fault::LinkDown(LinkFault { kind: LinkFaultKind::RadioFailed, detail });
    assert_eq!(
        wording::fault(&fault),
        "link down: the Pager's Bluetooth failed; if it stays, stop the capture and start again"
    );
    let why = NotReady::Down {
        reason: wartui_bridge::reasons::RADIO_NOT_RESPONDING.to_owned(),
        cause: DisconnectCause::RadioFailed,
    };
    assert_eq!(
        wording::not_ready(&why),
        "the Pager's Bluetooth failed; if it stays, press B and start again"
    );
}

#[test]
fn pairing_wording_leaves_out_stack_words_when_the_pagers_bluetooth_fails() {
    let radio = TransportError::Radio { kind: RadioErrorKind::Other, said: POISON.to_owned() };
    for failure in [
        PairFailure::NotFound(TransportError::Bluetooth(POISON.to_owned())),
        PairFailure::NotFound(radio),
        PairFailure::Unavailable(POISON.to_owned()),
        PairFailure::Stack(POISON.to_owned()),
    ] {
        assert_eq!(wording::pair_failure(&failure), "the Pager's Bluetooth failed; try again");
    }
    let unpaired = PairFailure::CouldNotPair { found: heard(), why: POISON.to_owned() };
    assert_eq!(wording::pair_failure(&unpaired), "could not pair with 9D:6C; try again");
}

#[test]
fn wording_is_plain_when_licenses_are_opened_from_home() {
    for text in [
        wording::LICENSES_ROW,
        wording::LICENSES_ROW_HINT,
        wording::LICENSES_TITLE,
        wording::LICENSES_HINT,
        wording::LICENSES_UNREAD,
    ] {
        assert_plain(text);
        assert_eq!(wording::ascii(text), text, "the atlas's characters alone");
    }
    // What failed, then what to do; why goes to the log.
    assert_eq!(
        wording::LICENSES_UNREAD,
        "The licenses file is missing from the payload. Install the payload again."
    );
}

/// Each link with each of Start's scan modes, `true` adding Bluetooth.
fn home_modes() -> impl Iterator<Item = (HomeLink, bool)> {
    HomeLink::ALL.into_iter().flat_map(|link| [(link, false), (link, true)])
}

#[test]
fn wording_is_plain_when_settings_are_opened_from_home_or_applied() {
    assert_plain(wording::DEVICE_SETTINGS_ELSEWHERE);
    for (link, bluetooth) in home_modes() {
        for &item in home_items(link) {
            assert_plain(wording::home_item(item, link, bluetooth));
        }
    }
    // Either Settings' notice. The save's error never reaches it: `steer` drops it, and the
    // Pager's `ui_state` tests feed both Settings a poisoned store.
    assert_eq!(wording::SETTINGS_SAVED, "settings applied and saved");
    assert_eq!(wording::SETTINGS_NOT_SAVED, "settings applied, not saved");
    for text in [wording::SETTINGS_SAVED, wording::SETTINGS_NOT_SAVED] {
        assert_plain(text);
    }
    // An apply that turns wardrive esp on says what it costs, saved or not.
    for (saved, said) in [
        (true, "settings applied and saved; open to any phone in range"),
        (false, "settings applied, not saved; open to any phone in range"),
    ] {
        assert_eq!(wording::settings_notice(saved, true), said);
        assert_plain(&wording::settings_notice(saved, true));
        let short = if saved { wording::SETTINGS_SAVED } else { wording::SETTINGS_NOT_SAVED };
        assert_eq!(wording::settings_notice(saved, false), short);
    }
}

#[test]
fn wording_is_plain_when_territories_row_is_shown() {
    assert_plain(wording::TERRITORIES_ROW);
    assert_eq!((wording::territories(true), wording::territories(false)), ("on", "off"));
    for on in [true, false] {
        assert_plain(wording::territories(on));
    }
}

#[test]
fn wording_is_plain_when_streets_row_is_shown() {
    assert_plain(wording::STREETS_ROW);
    assert_eq!((wording::streets(true), wording::streets(false)), ("on", "off"));
    for on in [true, false] {
        assert_plain(wording::streets(on));
    }
}

#[test]
fn wording_draws_attribution_in_atlas_characters_when_streets_are_shown() {
    // The atlas has no `©`.
    assert_eq!(wording::ascii(wording::MAP_ATTRIBUTION), "(c) OpenStreetMap");
    assert_plain(&wording::ascii(wording::MAP_ATTRIBUTION));
}

#[test]
fn wording_is_plain_when_map_refresh_row_is_shown() {
    assert_plain(wording::MAP_REFRESH_ROW);
    let said: Vec<&str> = PagerMapRefresh::ALL.into_iter().map(wording::map_refresh).collect();
    assert_eq!(said, ["1 a second", "2 a second", "4 a second"]);
    for value in said {
        assert_plain(value);
    }
}

#[test]
fn wording_is_plain_when_keep_radius_row_is_shown() {
    assert_plain(wording::KEEP_RADIUS_ROW);
    let said: Vec<&str> = PagerKeepRadius::ALL.into_iter().map(wording::keep_radius).collect();
    assert_eq!(said, ["80 km (50 mi)", "160 km (100 mi)", "400 km (250 mi)"]);
    for radius in PagerKeepRadius::ALL {
        assert_plain(wording::keep_radius(radius));
        assert_plain(&wording::keep_area(radius));
    }
}

#[test]
fn wording_is_plain_when_saved_streets_row_is_shown() {
    assert_plain(wording::SAVED_STREETS_ROW);
    let said: Vec<&str> = PagerSavedStreets::ALL.into_iter().map(wording::saved_streets).collect();
    assert_eq!(said, ["50 MB", "100 MB", "200 MB"]);
    for size in PagerSavedStreets::ALL {
        assert_plain(wording::saved_streets(size));
    }
}

/// Every way a keep for offline ends.
const EVERY_KEEP_END: [keep::End; 12] = [
    keep::End::Kept { tiles: Some(2_480), territories: true },
    keep::End::Kept { tiles: Some(1), territories: false },
    keep::End::Kept { tiles: None, territories: true },
    keep::End::Capped { tiles: 1_200, of: 2_480 },
    keep::End::NoRoom,
    keep::End::Unreached,
    keep::End::KeyRefused,
    keep::End::Refused(keep::Site::Territories),
    keep::End::Refused(keep::Site::Streets),
    keep::End::Unsaved,
    keep::End::Stopped,
    keep::End::Canceled,
];

#[test]
fn wording_is_plain_when_keep_page_and_map_line_are_shown() {
    for line in [
        wording::KEEP_TITLE,
        wording::KEEP_HINT,
        wording::KEEP_OK_HINT,
        wording::KEEP_CANCEL_HINT,
        wording::KEEP_NOTHING_HINT,
        wording::KEEP_NO_POSITION,
        wording::KEEP_NOTHING_KEPT,
        wording::KEEP_ADDS,
        wording::AREAS_TITLE,
        wording::AREAS_NONE,
        wording::AREAS_READING,
        wording::AREAS_HINT,
        wording::AREAS_BACK_HINT,
        wording::AREAS_KEEP_RUNS,
        wording::AREA_REMOVE_TITLE,
        wording::AREA_REMOVE_HINT,
        wording::AREA_NOT_REMOVED,
        wording::AREA_REMOVE_STOPPED,
    ] {
        assert_plain(line);
    }
    for end in EVERY_KEEP_END {
        assert_plain(&wording::keep_ended(end));
    }
    assert_eq!(
        wording::keep_ended(keep::End::Capped { tiles: 1_200, of: 2_480 }),
        "saved 1,200 of 2,480 tiles; stopped at 50 MB"
    );
    for part in [keep::Part::Starting, keep::Part::Territories, keep::Part::Streets] {
        for (on, of) in [(0, 0), (340, 2_480)] {
            assert_plain(&wording::keep_progress(keep::Progress { part, on, of }));
        }
    }
    let size = Some((9..=14, 2_480));
    assert_eq!(wording::keep_streets(true, size.clone(), None), "streets: zoom 9-14, 2,480 tiles");
    assert_eq!(
        wording::keep_streets(true, size.clone(), Some((1_204, 1_300))),
        "streets: zoom 9-14, 1,204 of 2,480 to fetch"
    );
    assert_eq!(
        wording::keep_streets(true, size.clone(), Some((2_480, 2_480))),
        "streets: zoom 9-14, 2,480 tiles to fetch"
    );
    assert_eq!(
        wording::keep_streets(true, size.clone(), Some((0, 0))),
        "streets: zoom 9-14, 2,480 tiles, up to date"
    );
    // Saved but not kept: a keep links them in.
    assert_eq!(
        wording::keep_streets(true, size.clone(), Some((0, 2_480))),
        "streets: zoom 9-14, 0 of 2,480 to fetch"
    );
    assert_eq!(wording::keep_streets(false, size, Some((0, 0))), "streets: off in Settings");
    assert_eq!(wording::keep_streets(true, None, None), "streets: none to save here");
    let survey = |keyed, requests| {
        let (areas, free, fetch, unkept) = (Vec::new(), None, None, None);
        Some(keep::Survey { keyed, requests, areas, free, fetch, unkept })
    };
    for (on, surveyed, said) in [
        (true, survey(true, Some(12)), "territories: 12 requests"),
        (true, survey(true, Some(1)), "territories: 1 request"),
        (true, survey(true, Some(0)), "territories: up to date"),
        (true, survey(true, None), "territories: none to save here"),
        (true, survey(false, None), "territories: no WDGWars key in wartui.toml"),
        (true, None, "territories: checking..."),
        (false, survey(true, Some(12)), "territories: off in Settings"),
    ] {
        assert_eq!(wording::keep_territories(on, surveyed.as_ref()), said);
        assert_plain(said);
    }
    let kept = [kept_area(1, (10.0, 20.0), 0, 31_249_999), kept_area(2, (0.0, 0.0), 0, 81_200_000)];
    assert_eq!(wording::keep_held(&kept[..1]), "saved now: 1 of 5 areas, 31.2 MB");
    assert_eq!(wording::keep_held(&kept), "saved now: 2 of 5 areas, 112.4 MB");
    for (age, said) in [
        (Duration::from_secs(59 * 60), "saved under an hour ago"),
        (Duration::from_secs(3_600), "saved 1 hour ago"),
        (Duration::from_secs(47 * 3_600), "saved 47 hours ago"),
        (Duration::from_secs(3 * 86_400), "saved 3 days ago"),
    ] {
        assert_eq!(wording::keep_age(age), said);
        assert_plain(said);
    }
    assert_eq!(wording::keep_held(&[]), wording::KEEP_NOTHING_KEPT);
}

/// The area `id` of 80 km around `(lat, lon)`, a synthetic place, kept `days` ago, of `bytes`.
fn kept_area(id: u64, (lat, lon): (f64, f64), days: u64, bytes: u64) -> keep::AreaNow {
    let age = Duration::from_secs(days * 86_400);
    keep::AreaNow {
        id,
        tiles: 2_480,
        bytes,
        age,
        kept_unix: 1_800_000_000 - i64::try_from(age.as_secs()).unwrap(),
        meters: 80_000,
        center: World::of(TrailPoint { lat, lon }),
    }
}

#[test]
fn wording_says_what_keep_does_to_areas_when_page_is_surveyed() {
    let at = World::of(TrailPoint { lat: 10.0, lon: 20.0 });
    let survey = |areas: Vec<keep::AreaNow>, free| keep::Survey {
        keyed: false,
        requests: None,
        areas,
        free,
        fetch: None,
        unkept: None,
    };
    // A degree of latitude is 111 km: a tenth of one is within a quarter of 80 km.
    let near = kept_area(3, (10.1, 20.0), 3, 31_200_000);
    let far = |id, days| kept_area(id, (f64::from(u8::try_from(id).unwrap()) * -5.0, 0.0), days, 1);
    let full: Vec<keep::AreaNow> = (1..=5).map(|id| far(id, 20 - id)).collect();
    let cases = [
        (survey(Vec::new(), None), "saving here adds an area".to_owned()),
        (survey(vec![far(1, 2)], Some(keep::ROOM_NEEDED)), "saving here adds an area".to_owned()),
        (
            survey(vec![far(1, 2), near], None),
            "saving here replaces the area saved 3 days ago".to_owned(),
        ),
        (
            survey(full.clone(), None),
            "5 areas saved; saving here replaces the oldest, saved 19 days ago".to_owned(),
        ),
        (
            survey(full, Some(280_400_000)),
            "not enough space: 280 MB free, saving needs 319 MB".to_owned(),
        ),
        (
            survey(Vec::new(), Some(keep::ROOM_NEEDED - 1)),
            "not enough space: 318 MB free, saving needs 319 MB".to_owned(),
        ),
    ];
    for (surveyed, said) in cases {
        assert_eq!(wording::keep_next(&surveyed, at), said);
        assert_plain(&said);
    }
}

#[test]
fn wording_words_kept_area_row_when_here_or_away() {
    let at = World::of(TrailPoint { lat: 10.0, lon: 20.0 });
    let here = kept_area(1, (10.1, 20.0), 3, 31_200_000);
    let away = keep::AreaNow { meters: 400_000, ..kept_area(2, (0.0, 20.0), 0, 50_000_000) };
    let rows = [
        (wording::area_row(&here, at), "saved 3 days ago, 80 km, 31.2 MB, here"),
        (wording::area_row(&away, at), "saved under an hour ago, 400 km, 50.0 MB, 1,112 km away"),
    ];
    for (row, said) in rows {
        assert_eq!(row, said);
        assert_plain(&row);
    }
}

#[test]
fn keep_line_words_failure_by_kind_when_territories_fail_in_stack_words() {
    for (error, _) in poisoned_fetches() {
        let unsaved = matches!(error, FetchError::Store(_));
        let end = keep::territory_end(&KeepOutcome::Failed(error)).expect("an end");
        assert_eq!(end == keep::End::Unsaved, unsaved);
        let said = wording::keep_ended(end);
        assert!(!said.contains(POISON), "{said}");
        assert_plain(&said);
    }
}

/// A fetch's failures, each carrying a stack's words where it carries any text.
fn poisoned_fetches() -> Vec<(FetchError, &'static str)> {
    let site = |error: SiteError| FetchError::Site(error);
    let unreached = wording::TERRITORY_UNREACHED;
    let refused = wording::TERRITORY_KEY_REFUSED;
    let failed = wording::TERRITORY_FAILED;
    vec![
        (
            site(SiteError::Unreached { url: POISON.to_owned(), error: POISON.to_owned() }),
            unreached,
        ),
        (site(SiteError::Unsent { url: POISON.to_owned(), error: POISON.to_owned() }), unreached),
        (site(SiteError::CredentialsRejected { reason: Some(POISON.to_owned()) }), refused),
        (site(SiteError::LoginRequired { location: POISON.to_owned() }), refused),
        (site(SiteError::Status { code: 500, said: Some(POISON.to_owned()) }), failed),
        (site(SiteError::Refused { reason: POISON.to_owned() }), failed),
        (site(SiteError::NotJson { quoted: POISON.to_owned() }), failed),
        (site(SiteError::Unread { error: POISON.to_owned() }), failed),
        (FetchError::Answer(AnswerError::Malformed { line: 1, column: 2 }), failed),
        (FetchError::Store(TerritoryError::Io(std::io::Error::other(POISON))), failed),
        (FetchError::RegionTooLarge, failed),
    ]
}

#[test]
fn territory_line_words_failure_by_kind_when_fetch_fails_in_stack_words() {
    for (error, line) in poisoned_fetches() {
        let failure = Failure::of(&error).expect("a failure");
        let said = wording::territory_line(failure.said());
        assert_eq!(said, line, "{error}");
        assert!(!said.contains(POISON), "{said}");
        assert_plain(said);
    }
    assert_eq!(Failure::of(&FetchError::Canceled), None);
}

#[test]
fn territory_line_says_each_state_plainly_when_said() {
    let lines = [
        (Said::KeyRefused, "WDGWars refused the key; check wartui.toml"),
        (Said::TooMany, "too many territories to draw; zoom in"),
        (Said::Fetching, "fetching territories"),
        (Said::Unreached, "WDGWars not reached; showing saved"),
        (Said::Failed, "territories not updated; showing saved"),
        (Said::NoneHere, "no territories held here yet"),
    ];
    for (said, line) in lines {
        assert_eq!(wording::territory_line(said), line);
        assert_plain(line);
    }
}

#[test]
fn wording_names_the_file_alone_when_a_delete_fails_in_os_words() {
    let path = std::path::PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.db");
    let failures = vec![(path, std::io::Error::other(POISON))];
    let text = wording::deleted(&Deleted { captures: 6, exports: 0, failures });
    assert_eq!(text, "deleted 6 of 7 captures: wartui-2026-12-05-14-30-07.db was not deleted");
    assert_plain(&text);
}

#[test]
fn receiver_wording_says_unreadable_alone_when_the_receiver_fails_in_os_words() {
    let failed = ReceiverView {
        summary: ReceiverSummary::Failed { reason: POISON.to_owned() },
        status: ReceiverStatus::Failed { reason: POISON.to_owned() },
        ..receiver(&on_usb(with_sky(9)))
    };
    assert_eq!(wording::receiver_summary(&failed), "the Pager's gps unreadable");
    assert_eq!(wording::receiver_status_on(Some(&failed)), "failed");
    assert_eq!(wording::receiver_status(Some(&failed)), "failed");
    let fault = wording::fault(&Fault::GpsUnreadable { reason: POISON.to_owned() });
    assert_eq!(fault, "the Pager's gps unreadable");
}

#[test]
fn upload_wording_is_plain_when_it_is_a_notice() {
    for line in [wording::UPLOAD_FINISHED, wording::NOT_UPLOADED, wording::UPLOAD_BUSY] {
        assert_plain(line);
    }
}

#[test]
fn upload_wording_is_plain_when_it_asks_to_stop() {
    for line in [
        wording::STOPPING,
        wording::SENDING_STOP_HINT,
        wording::SENDING_HINT,
        wording::STOP_HINT,
        wording::BACK_HINT,
        wording::STOP_TITLE,
        wording::STOP_FINISHES,
    ] {
        assert_plain(line);
    }
    for (left, line) in [(1, "1 capture won't be sent."), (3, "3 captures won't be sent.")] {
        assert_eq!(wording::stop_leaves(left), line);
        assert_plain(line);
    }
}

#[test]
fn upload_wording_is_plain_when_it_asks_to_exit() {
    for line in
        [wording::EXIT_TITLE, wording::EXIT_SENDING, wording::EXIT_CUTS_OFF, wording::EXIT_HINT]
    {
        assert_plain(line);
    }
    for (left, line) in
        [(1, "1 more capture won't be sent."), (3, "3 more captures won't be sent.")]
    {
        assert_eq!(wording::exit_leaves(left), line);
        assert_plain(line);
    }
}

#[test]
fn upload_wording_names_the_failed_step_when_a_capture_fails_in_stack_words() {
    use wartui_app::export::ExportError;
    use wartui_app::upload::{Refusal, SendError, SiteError};
    use wartui_core::store::UploadSite;

    let poison = || std::io::Error::other(POISON);
    let site = |error| wording::site_error(UploadSite::Wigle, &error);
    let lines = [
        wording::refusal(&Refusal::Write(poison())),
        wording::refusal(&Refusal::Running),
        wording::export_failed(&ExportError::Create(poison())),
        site(SiteError::Unsent { url: "http://127.0.0.1:9".to_owned(), error: POISON.to_owned() }),
        site(SiteError::Unreached {
            url: "http://127.0.0.1:9".to_owned(),
            error: POISON.to_owned(),
        }),
        site(SiteError::Unread { error: POISON.to_owned() }),
        wording::send_error(UploadSite::Wdgwars, &SendError::NoConsent),
    ];
    for line in &lines {
        assert_plain(line);
        assert!(!line.contains("257"), "{line}");
    }
    assert_eq!(lines[3], "WiGLE could not be reached: check the Pager's connection");
}

#[test]
fn map_wording_never_says_jargon_when_it_says_what_a_does_or_the_scale() {
    for line in [wording::MAP_RECENTER, wording::MAP_NO_POSITION, wording::MAP_WHOLE_TRAIL] {
        assert_plain(line);
        // The top line is one short line.
        assert!(line.len() <= 20, "{line}");
    }
    for line in [wording::MAP_UNREADABLE, wording::MAP_NO_POSITIONS, wording::MAP_PLUG_RECEIVER] {
        assert_plain(line);
        assert!(line.len() <= 40, "{line}");
    }
    for meters in [10, 500, 1_000, 2_000, 200_000] {
        assert_plain(&wording::scale(meters));
    }
}

#[test]
fn map_counts_name_bluetooth_only_when_its_count_is_given() {
    let wifi = wartui_app::view::approx(4_812);
    assert_eq!(wording::map_counts(4_812, None), format!("APs: {wifi}"));
    let bluetooth = wartui_app::view::approx(637);
    assert_eq!(wording::map_counts(4_812, Some(637)), format!("APs: {wifi} BT: {bluetooth}"));
    for line in [wording::map_counts(u64::MAX, Some(u64::MAX)), wording::MAP_GPS.to_owned()] {
        assert_plain(&line);
    }
}

#[test]
fn map_wording_says_what_the_receiver_needs_when_home_map_has_no_position() {
    let line = |seen| wording::map_line(&MapScreen { of: MapOf::Home(seen), ..MapScreen::home() });
    assert_eq!(line(Seen::Absent), Some("plug a gps receiver into the USB-A port"));
    assert_eq!(line(Seen::Unreadable), Some(wording::GPS_UNREADABLE));
    assert_eq!(line(Seen::Found), Some(wording::MAP_NO_POSITION));
    // With a position it says nothing while following, and what A does once moved off.
    let here = Some(World::of(crate::common::DRIVE_END));
    let mut map = MapScreen { of: MapOf::Home(Seen::Absent), here, ..MapScreen::home() };
    assert_eq!(wording::map_line(&map), None);
    map.camera.following = false;
    assert_eq!(wording::map_line(&map), Some(wording::MAP_RECENTER));
}

#[test]
fn map_wording_says_why_a_capture_map_is_empty_when_its_read_says_so() {
    let unreadable = Some(Outcome::Unreadable);
    let unplaced = Some(Outcome::Read { total_aps: 40, positioned: false });
    let placed = Some(Outcome::Read { total_aps: 40, positioned: true });
    let saved = |read, following| {
        let mut map = MapScreen { read, ..MapScreen::saved(Vec::new(), 0) };
        map.camera.following = following;
        wording::map_line(&map)
    };
    for following in [true, false] {
        // Why it is empty takes the line over what A does.
        assert_eq!(saved(unreadable, following), Some("this capture is unreadable"));
        assert_eq!(saved(unplaced, following), Some("no positions in this capture"));
    }
    assert_eq!(saved(placed, true), None);
    assert_eq!(saved(placed, false), Some(wording::MAP_WHOLE_TRAIL));
    assert_eq!(saved(None, false), Some(wording::MAP_WHOLE_TRAIL));
    // The live map says its capture is unreadable, position or not; with no row placed yet it
    // waits for a position as before.
    let here = Some(World::of(crate::common::DRIVE_END));
    for at in [None, here] {
        let live = MapScreen { read: unreadable, ..MapScreen::live(at) };
        assert_eq!(wording::map_line(&live), Some(wording::MAP_UNREADABLE));
    }
    let live = MapScreen { read: unplaced, ..MapScreen::live(None) };
    assert_eq!(wording::map_line(&live), Some(wording::MAP_NO_POSITION));
    let live = MapScreen { read: unplaced, ..MapScreen::live(here) };
    assert_eq!(wording::map_line(&live), None);
}
