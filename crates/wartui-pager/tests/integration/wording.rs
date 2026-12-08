//! The Pager's words call the board a device and name none of its parts: no text it words for the
//! operator says "bridge", "CH343", "carrier" or the chip `C5`, or a state named for them.

use crate::common::{BOARDS, SIZES, every_fault, every_note, fleet_of, longest_view, view};
use wartui_app::ops::NotReady;
use wartui_app::settings::form::{Lock, Row};
use wartui_app::settings::{Applied, SaveError, SettingsEdit};
use wartui_app::view::{Fault, NodeStatus, Planning, View};
use wartui_bridge::{DisconnectCause, TransportError};
use wartui_core::engine::{NO_CARRIER, power_cycled_text};
use wartui_pager::fonts::Fonts;
use wartui_pager::screen::{self, Item};
use wartui_pager::ui::{Screen, UiState};
use wartui_pager::wording;
use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::fan::FanDuty;
use wartui_proto::link::{BRIDGE_VERSION, End, PowerOutcome, Standing};
use wartui_proto::plan::{ChannelPool, PlanSettings};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::SdSpeed;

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
        assert_plain(&wording::applied(&edit, &applied));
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
            Screen::Home { cursor: 0 },
            Screen::Connecting,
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
