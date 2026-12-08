//! The Pager's words call the board a device: no text it words for the operator says "bridge".

use crate::common::{every_fault, every_note};
use wartui_app::ops::NotReady;
use wartui_app::settings::form::{Lock, Row};
use wartui_app::settings::{Applied, SaveError, SettingsEdit};
use wartui_app::view::Fault;
use wartui_bridge::{DisconnectCause, TransportError};
use wartui_pager::wording;
use wartui_proto::fan::FanDuty;
use wartui_proto::link::{BRIDGE_VERSION, End, Standing};
use wartui_proto::plan::{ChannelPool, PlanSettings};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::SdSpeed;

fn assert_no_bridge(text: &str) {
    assert!(!text.to_lowercase().contains("bridge"), "{text}");
}

#[test]
fn wording_never_says_bridge_when_given_any_fault() {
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
        assert_no_bridge(&wording::fault(fault));
    }
}

#[test]
fn wording_never_says_bridge_when_given_any_note() {
    for note in every_note() {
        assert_no_bridge(&wording::note(&note));
    }
    let host_older = wartui_app::view::Note::BridgeMinorApart {
        bridge: BRIDGE_VERSION,
        host: BRIDGE_VERSION,
        older: End::Host,
    };
    assert_no_bridge(&wording::note(&host_older));
}

#[test]
fn wording_never_says_bridge_when_given_any_standing() {
    let standings = [
        Standing::Same,
        Standing::Fewer { older: End::Bridge },
        Standing::Fewer { older: End::Host },
        Standing::Apart { older: End::Bridge },
        Standing::Apart { older: End::Host },
        Standing::OtherBuild,
    ];
    for standing in standings {
        assert_no_bridge(&wording::incompatible(BRIDGE_VERSION, BRIDGE_VERSION, standing));
    }
}

#[test]
fn wording_never_says_bridge_when_the_wait_for_ready_ends() {
    let cause = DisconnectCause::Other;
    let reasons = [
        NotReady::Down { reason: TransportError::NoBridgeFound.to_string(), cause },
        NotReady::Retried { reason: TransportError::NoBridgeFound.to_string(), cause },
        NotReady::Closed,
        NotReady::SilentAfterPairing,
        NotReady::PairingRanOut,
    ];
    for why in &reasons {
        assert_no_bridge(&wording::not_ready(why));
    }
    for text in [wording::CONNECTING, wording::NO_BRIDGE, wording::NOT_CONNECTED] {
        assert_no_bridge(text);
    }
    assert_no_bridge(&wording::held_port("/dev/ttyACM0"));
}

#[test]
fn wording_never_says_bridge_when_given_any_settings_row_or_lock() {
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
        assert_no_bridge(wording::row(row));
    }
    let locks = [Lock::NoBridge, Lock::NoFan, Lock::ScanStopped, Lock::EvenDeal, Lock::NoSlot];
    for lock in locks {
        assert_no_bridge(wording::lock(lock));
    }
}

#[test]
fn wording_never_says_bridge_when_every_setting_is_applied() {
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
        assert_no_bridge(&wording::applied(&edit, &applied));
    }
}
