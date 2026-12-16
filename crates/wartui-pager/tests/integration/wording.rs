//! The Pager's words call the board a device and name none of its parts: no text it words for the
//! operator says "bridge", "CH343", "carrier" or the chip `C5`, or a state named for them. Over
//! Bluetooth, none names what owns the Pager's adapter, a protocol's parts, or a desktop's command.

use crate::common::{
    BOARDS, SIZES, every_fault, every_note, every_pair_failure, every_pair_step, fleet_of,
    longest_view, on_usb, paired, searching, view, with_sky,
};
use wartui_app::ops::{NotReady, PairFailure};
use wartui_app::settings::form::{Lock, Row};
use wartui_app::settings::{Applied, Link, PagerScreen, SaveError, SettingsEdit};
use wartui_app::view::{
    Fault, LinkFault, LinkFaultKind, NodeStatus, Note, Planning, ReceiverPort, ReceiverStatus,
    ReceiverSummary, ReceiverView, View,
};
use wartui_bridge::{DisconnectCause, TransportError};
use wartui_core::engine::{NO_CARRIER, StopReason, WriteFailure, power_cycled_text};
use wartui_core::space::{RESERVE, WARN};
use wartui_pager::fonts::Fonts;
use wartui_pager::screen::{self, Item};
use wartui_pager::ui::{HomeItem, PairPage, Screen, UiState, home_items};
use wartui_pager::wording;
use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::fan::FanDuty;
use wartui_proto::link::{BRIDGE_VERSION, End, PowerOutcome, Standing};
use wartui_proto::plan::{ChannelPool, PlanSettings};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::SdSpeed;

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
/// named for them, or the chip `C5` as a word of its own. A `:` joins a word, so an address's
/// octet is never read as the chip.
fn assert_plain(text: &str) {
    let lower = text.to_lowercase();
    for word in ["bridge", "ch343", "carrier", "host behind", "off bus", "store dropped"] {
        assert!(!lower.contains(word), "{word}: {text}");
    }
    let joined = |c: char| c.is_alphanumeric() || c == ':' || c == '_';
    assert!(!text.split(|c: char| !joined(c)).any(|word| word == "C5"), "C5: {text}");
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
        Row::Bluetooth,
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
    let locks = [Lock::NoBridge, Lock::NoFan, Lock::ScanStopped, Lock::EvenDeal, Lock::NoSlot];
    for lock in locks {
        assert_plain(wording::lock(lock));
    }
}

#[test]
fn wording_never_says_jargon_when_every_setting_is_applied() {
    for on in [true, false] {
        let edit = SettingsEdit {
            pool: Some(ChannelPool::All),
            planner: Some(PlanSettings::default()),
            fan: Some(FanDuty::FULL),
            bluetooth: Some(on),
            wardrive_esp: Some(on),
            sd_log: Some(on),
            sd_speed: Some(SdSpeed::Mhz20),
            gps_rate: Some(5),
            ..SettingsEdit::default()
        };
        let applied =
            Applied { remember: Some(on), wait_for_fix_moved: on, saved: Err(SaveError::Nowhere) };
        for screen in PagerScreen::ALL {
            assert_plain(&wording::applied(&edit, Some(screen), &applied));
        }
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
        NodeStatus::Stale,
        NodeStatus::Rebooted { times: 2 },
        NodeStatus::Alive,
    ];
    for status in statuses {
        assert_plain(&wording::status(status));
    }
    let plannings = [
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
    views.push(longest_view());
    for view in &views {
        let index = view.nodes.first().map_or(0, |node| node.slot.index);
        let slot = Slot::from_u8(index).expect("a slot");
        let screens = [
            Screen::Home { cursor: HomeItem::Wifi },
            Screen::Connecting,
            Screen::Readying,
            Screen::Returning,
            Screen::Pairing(PairPage::default()),
            Screen::Fleet { selected: index },
            Screen::Node { index },
            Screen::PowerCycle { index, slot, label: "N1".to_owned() },
            Screen::Menu { cursor: 0 },
            Screen::Gps,
            Screen::Faults { scroll: 0 },
            Screen::ConfirmStop,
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
        wording::ADAPTER_STILL_HELD,
        wording::CONNECTING_BLUETOOTH,
        wording::PAIR_TITLE,
        wording::PAIR_AGAIN,
        wording::PAIR_HINT,
        wording::PAIR_ENDED_HINT,
        wording::PAIR_AGAIN_HINT,
        wording::HOME_HINT,
        wording::HOME_LINK_HINT,
    ];
    for text in fixed {
        assert_plain_bluetooth(text);
    }
    for link in [Link::Usb, Link::Bluetooth] {
        for &item in home_items(link) {
            assert_plain_bluetooth(wording::home_item(item, link));
        }
    }
    assert_eq!(
        wording::link_unsaved("wartui.toml: permission denied"),
        "the link is kept for this run only, not saved: wartui.toml: permission denied"
    );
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
        assert_plain(&text);
        // A failure of the Pager's own Bluetooth ends in the stack's words.
        if !text.contains("the Pager's Bluetooth failed") {
            assert_plain_bluetooth(&text);
        }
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
