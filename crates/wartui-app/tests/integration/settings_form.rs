//! A settings screen's rules, `settings::form`: each row's seed, step and lock, and the edit the
//! rows make.

use crate::common;

use std::sync::Arc;

use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{
    ApiKeys, Link, Settings, SettingsEdit, SettingsStore, SsidRefusal, parse,
};
use wartui_app::view::View;
use wartui_bridge::remember::BridgeMemory;
use wartui_core::engine::Snapshot;
use wartui_core::ubx;
use wartui_proto::fan::{FanDuty, FanStats};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{SdState, SdStatus};
use wartui_proto::plan::{ChannelPool, PlanSettings, Planner, SparseNodes};
use wartui_proto::sd::SdSpeed;

use crate::common::{BRIDGE, Fake, running, snapshot};

/// Every row, top to bottom.
const ROWS: [Row; 11] = [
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

/// Settings kept in a store holding `text`, with remembering on.
fn kept(text: &str) -> Settings {
    let store = Fake::holding(text);
    let saved = parse(text).expect("valid settings");
    Settings::new(Some(store as Arc<dyn SettingsStore>), saved, BridgeMemory::default())
}

/// What a front end shows of `snapshot`, over USB.
fn usb(snapshot: &Snapshot) -> View {
    View::of(snapshot, Link::Usb)
}

/// A running capture whose bridge has reported every one of its settings, a card slot included.
fn reporting() -> Snapshot {
    let mut snapshot = running(Vec::new());
    snapshot.pool = Some(ChannelPool::All);
    snapshot.planner =
        Some(PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO });
    snapshot.scan = Some(ScanMode::Wifi);
    snapshot.wardrive_esp = Some(false);
    snapshot.sd_log = Some(false);
    snapshot.sd_speed = Some(SdSpeed::Mhz8);
    snapshot.gps_rate_hz = 1;
    let status = snapshot.bridge_status.as_mut().expect("a status");
    status.fan = Some(FanStats { duty: duty(40), rpm: None });
    status.sd = Some(SdStatus::card(SdState::Ready, 60_350, Some(55_000)));
    snapshot
}

/// [`reporting`] with the fan at `pct`.
fn with_fan(pct: u8) -> Snapshot {
    let mut snapshot = reporting();
    snapshot.bridge_status.as_mut().expect("a status").fan =
        Some(FanStats { duty: duty(pct), rpm: None });
    snapshot
}

/// [`reporting`] with the bridge dealing with `planner`.
fn with_planner(planner: PlanSettings) -> Snapshot {
    Snapshot { planner: Some(planner), ..reporting() }
}

/// The form a screen opens on `snapshot`, over settings that hold nothing.
fn open(snapshot: &Snapshot) -> Form {
    Form::open(&usb(snapshot), &kept(""))
}

fn duty(pct: u8) -> FanDuty {
    FanDuty::new(pct).expect("in range")
}

fn weighted(sparse_nodes: SparseNodes) -> PlanSettings {
    PlanSettings { planner: Planner::Weighted, sparse_nodes }
}

fn sparse(n: u8) -> SparseNodes {
    SparseNodes::fixed(n).expect("in range")
}

#[test]
fn form_wraps_pool_when_stepped_past_either_end() {
    let mut form = open(&reporting());

    form.step(Row::Pool, -1);
    assert_eq!(form.pool(), Some(ChannelPool::Us), "wraps from the start to the end");
    form.step(Row::Pool, 1);
    assert_eq!(form.pool(), Some(ChannelPool::All), "wraps from the end to the start");
    for expected in [ChannelPool::Eu, ChannelPool::Us, ChannelPool::All] {
        form.step(Row::Pool, 1);
        assert_eq!(form.pool(), Some(expected), "steps forward one at a time");
    }
}

#[test]
fn form_wraps_planner_when_stepped_past_either_end() {
    let mut form = open(&reporting());
    let planner = |form: &Form| form.planner().map(|settings| settings.planner);

    form.step(Row::Planner, -1);
    assert_eq!(planner(&form), Some(Planner::Weighted), "wraps from the start to the end");
    form.step(Row::Planner, 1);
    assert_eq!(planner(&form), Some(Planner::Even), "wraps from the end to the start");
    form.step(Row::Planner, 1);
    assert_eq!(planner(&form), Some(Planner::Weighted));
}

#[test]
fn form_wraps_sd_speed_when_stepped_past_either_end() {
    let mut form = open(&reporting());

    form.step(Row::SdSpeed, -1);
    assert_eq!(form.sd_speed(), Some(SdSpeed::Mhz20), "wraps from the start to the end");
    form.step(Row::SdSpeed, 1);
    assert_eq!(form.sd_speed(), Some(SdSpeed::Mhz8), "wraps from the end to the start");
}

#[test]
fn form_stops_fan_at_0_and_100_when_stepped_past_ends() {
    let mut form = open(&with_fan(3));
    form.step(Row::Fan, -1);
    assert_eq!(form.fan(), Some(duty(0)), "stops at 0");
    form.step(Row::Fan, -1);
    assert_eq!(form.fan(), Some(duty(0)));

    let mut form = open(&with_fan(42));
    form.step(Row::Fan, 1);
    assert_eq!(form.fan(), Some(duty(47)), "steps by 5");

    let mut form = open(&with_fan(95));
    form.step(Row::Fan, 1);
    assert_eq!(form.fan(), Some(FanDuty::FULL));
    form.step(Row::Fan, 1);
    assert_eq!(form.fan(), Some(FanDuty::FULL), "stops at 100 rather than wrapping");
}

#[test]
fn form_stops_sparse_nodes_at_auto_and_max_when_stepped_past_ends() {
    let mut form = open(&with_planner(weighted(SparseNodes::AUTO)));
    let count = |form: &Form| form.planner().map(|settings| settings.sparse_nodes);

    form.step(Row::SparseNodes, -1);
    assert_eq!(count(&form), Some(SparseNodes::AUTO), "stops at auto");
    for n in 1..=SparseNodes::MAX {
        form.step(Row::SparseNodes, 1);
        assert_eq!(count(&form), Some(sparse(n)));
    }
    form.step(Row::SparseNodes, 1);
    assert_eq!(count(&form), Some(sparse(SparseNodes::MAX)), "stops at the most");
}

#[test]
fn form_stops_gps_rate_at_range_ends_when_stepped_past_ends() {
    let (lowest, highest) = (*ubx::RATE_HZ.start(), *ubx::RATE_HZ.end());
    let mut form = open(&Snapshot { gps_rate_hz: lowest, ..reporting() });

    form.step(Row::GpsRate, -1);
    assert_eq!(form.gps_rate(), lowest, "stops at the lowest");
    for _ in lowest..highest {
        form.step(Row::GpsRate, 1);
    }
    assert_eq!(form.gps_rate(), highest);
    form.step(Row::GpsRate, 1);
    assert_eq!(form.gps_rate(), highest, "stops at the highest");
}

#[test]
fn form_flips_toggle_rows_when_stepped() {
    let mut form = open(&reporting());
    let toggles = |form: &Form| {
        [
            form.bluetooth(),
            form.wardrive_esp(),
            form.sd_log(),
            Some(form.remember_bridge()),
            Some(form.wait_for_fix()),
        ]
    };
    let rows = [Row::Bluetooth, Row::WardriveEsp, Row::SdLog, Row::RememberBridge, Row::WaitForFix];
    // Remember is on by default, and an absent wait-for-fix means wait.
    let seeded = [Some(false), Some(false), Some(false), Some(true), Some(true)];
    assert_eq!(toggles(&form), seeded);

    for row in rows {
        form.step(row, 0);
    }
    assert_eq!(toggles(&form), seeded, "a step of 0 flips nothing");

    for row in rows {
        form.step(row, 1);
    }
    assert_eq!(toggles(&form), [Some(true), Some(true), Some(true), Some(false), Some(false)]);

    for row in rows {
        form.step(row, -1);
    }
    assert_eq!(toggles(&form), seeded, "either direction flips");
}

#[test]
fn form_sends_both_planner_values_when_only_sparse_nodes_moved() {
    let mut form = open(&with_planner(weighted(sparse(2))));

    form.step(Row::SparseNodes, 1);

    // One command carries the pair, so the unmoved planner travels with the count.
    assert_eq!(form.edit().planner, Some(weighted(sparse(3))));
}

#[test]
fn form_omits_row_from_edit_when_row_unmoved_or_moved_back() {
    let mut form = open(&with_planner(weighted(sparse(2))));
    let unmoved = form.edit();
    let bridge_rows = |edit: &SettingsEdit| {
        (
            edit.pool,
            edit.planner,
            edit.fan,
            edit.bluetooth,
            edit.wardrive_esp,
            edit.sd_log,
            edit.sd_speed,
            edit.gps_rate,
        )
    };
    assert_eq!(bridge_rows(&unmoved), (None, None, None, None, None, None, None, None));

    let moved = [
        Row::Pool,
        Row::SparseNodes,
        Row::Planner,
        Row::Fan,
        Row::Bluetooth,
        Row::WardriveEsp,
        Row::SdLog,
        Row::SdSpeed,
        Row::GpsRate,
    ];
    for row in moved {
        form.step(row, 1);
    }
    let edit = form.edit();
    assert_eq!(edit.pool, Some(ChannelPool::Eu));
    assert_eq!(
        edit.planner,
        Some(PlanSettings { planner: Planner::Even, sparse_nodes: sparse(3) })
    );
    assert_eq!(edit.fan, Some(duty(45)));
    assert_eq!(edit.bluetooth, Some(true));
    assert_eq!(edit.wardrive_esp, Some(true));
    assert_eq!(edit.sd_log, Some(true));
    assert_eq!(edit.sd_speed, Some(SdSpeed::Mhz20));
    assert_eq!(edit.gps_rate, Some(2));

    // Back where each was seeded: the sparse nodes row steps only under the weighted planner, so
    // the planner goes back first.
    for row in moved.into_iter().rev() {
        form.step(row, -1);
    }
    assert_eq!(form.edit(), unmoved, "a row moved back is unmoved");
}

#[test]
fn form_returns_keys_ssids_remember_and_wait_unchanged_when_nothing_touched() {
    // `Controls::apply` saves all four, so an edit that left them at their defaults would wipe
    // the keys and turn both switches off.
    let text = "excluded-ssids = [\"OnlyInTheFile\"]\n\n\
                [gps]\nwait-for-fix = true\n\n\
                [api-keys]\nwdgwars = \"abc123def456\"\nwigle-name = \"AIDexamplename\"\n\
                wigle-token = \"exampletoken789\"\n";
    let settings = kept(text);
    let mut snapshot = reporting();
    snapshot.excluded_ssids = vec!["HomeNet".to_owned(), "Pixel 9".to_owned()];

    let form = Form::open(&usb(&snapshot), &settings);
    let edit = form.edit();

    let keys = ApiKeys {
        wdgwars: "abc123def456".to_owned(),
        wigle_name: "AIDexamplename".to_owned(),
        wigle_token: "exampletoken789".to_owned(),
    };
    assert_eq!(edit.api_keys, keys);
    assert_eq!(edit.excluded_ssids, ["HomeNet", "Pixel 9"], "the list in force, not the file's");
    assert!(edit.remember_bridge, "remembering is on");
    assert!(edit.wait_for_fix, "the file waits");
    assert_eq!((form.api_keys(), form.excluded()), (&keys, &edit.excluded_ssids[..]));
}

/// The form a screen opens on a running capture that excludes `ssids`.
fn excluding(ssids: &[&str]) -> Form {
    let mut snapshot = reporting();
    snapshot.excluded_ssids = ssids.iter().map(|&ssid| ssid.to_owned()).collect();
    open(&snapshot)
}

#[test]
fn form_adds_excluded_ssid_when_check_passes() {
    let mut form = excluding(&["HomeNet"]);

    assert_eq!(form.add_excluded("Pixel 9".to_owned()), Ok(()));

    assert_eq!(form.excluded(), ["HomeNet", "Pixel 9"]);
    assert_eq!(form.edit().excluded_ssids, ["HomeNet", "Pixel 9"]);
}

#[test]
fn form_refuses_excluded_ssid_when_empty_too_long_or_listed() {
    let cases = [
        (String::new(), SsidRefusal::Empty),
        ("x".repeat(33), SsidRefusal::TooLong),
        ("HomeNet".to_owned(), SsidRefusal::Listed),
    ];
    for (ssid, why) in cases {
        let mut form = excluding(&["HomeNet"]);

        assert_eq!(form.add_excluded(ssid.clone()), Err(why), "{ssid:?}");

        assert_eq!(form.excluded(), ["HomeNet"], "{ssid:?} is not added");
    }
}

#[test]
fn form_removes_excluded_ssid_when_index_in_range() {
    let mut form = excluding(&["HomeNet", "Pixel 9", "Work"]);

    assert_eq!(form.remove_excluded(1).as_deref(), Some("Pixel 9"));
    assert_eq!(form.excluded(), ["HomeNet", "Work"]);

    assert_eq!(form.remove_excluded(2), None, "past the end");
    assert_eq!(form.excluded(), ["HomeNet", "Work"], "nothing removed");
}

#[test]
fn form_locks_no_bridge_when_link_down() {
    let mut snapshot = reporting();
    snapshot.link_up = false;
    let view = usb(&snapshot);
    let form = Form::open(&view, &kept(""));

    for row in [
        Row::Pool,
        Row::Planner,
        Row::SparseNodes,
        Row::Fan,
        Row::WardriveEsp,
        Row::SdLog,
        Row::SdSpeed,
    ] {
        assert_eq!(form.lock(row, &view), Some(Lock::NoBridge), "{row:?}");
    }
    // The run holds the scan mode, and the host the rest.
    for row in [Row::Bluetooth, Row::RememberBridge, Row::WaitForFix, Row::GpsRate] {
        assert_eq!(form.lock(row, &view), None, "{row:?}");
    }
}

#[test]
fn form_locks_no_fan_when_link_up_without_fan() {
    let mut snapshot = reporting();
    snapshot.bridge_status.as_mut().expect("a status").fan = None;
    let view = usb(&snapshot);

    let form = Form::open(&view, &kept(""));

    assert_eq!(form.lock(Row::Fan, &view), Some(Lock::NoFan));
    assert_eq!(form.lock(Row::Fan, &usb(&reporting())), Some(Lock::NoFan), "as it opened");
}

#[test]
fn form_locks_scan_stopped_on_bluetooth_when_scan_stopped() {
    let view = usb(&Snapshot { scan: Some(ScanMode::Stopped), ..reporting() });

    let form = Form::open(&view, &kept(""));

    assert_eq!(form.lock(Row::Bluetooth, &view), Some(Lock::ScanStopped));
}

#[test]
fn form_locks_even_deal_on_sparse_nodes_when_planner_is_even() {
    let view = usb(&with_planner(PlanSettings { planner: Planner::Even, sparse_nodes: sparse(2) }));

    let form = Form::open(&view, &kept(""));

    assert_eq!(form.lock(Row::SparseNodes, &view), Some(Lock::EvenDeal));
    assert_eq!(form.lock(Row::Planner, &view), None, "the planner itself steps");
}

#[test]
fn form_locks_no_slot_on_sd_rows_when_bridge_reports_no_slot() {
    let mut snapshot = reporting();
    snapshot.bridge_status.as_mut().expect("a status").sd = None;
    snapshot.sd_log = None;
    snapshot.sd_speed = None;
    let view = usb(&snapshot);

    let form = Form::open(&view, &kept(""));

    assert_eq!(form.lock(Row::SdLog, &view), Some(Lock::NoSlot));
    assert_eq!(form.lock(Row::SdSpeed, &view), Some(Lock::NoSlot));
}

#[test]
fn form_follows_live_view_for_no_slot_when_slot_state_changes_after_open() {
    // Open with the link up before the bridge's first `Status`: the card is still `Waiting`.
    let mut waiting = reporting();
    waiting.bridge_status = None;
    waiting.sd_log = None;
    waiting.sd_speed = None;
    let opened = usb(&waiting);
    let form = Form::open(&opened, &kept(""));
    assert_eq!(form.lock(Row::SdLog, &opened), Some(Lock::NoBridge));

    // The `Status` that follows reports no slot, and the same form reads it.
    let mut no_slot = waiting.clone();
    no_slot.bridge_status = Some(common::status());
    let live = usb(&no_slot);
    assert_eq!(form.lock(Row::SdLog, &live), Some(Lock::NoSlot));
    assert_eq!(form.lock(Row::SdSpeed, &live), Some(Lock::NoSlot));

    // The link drops: the card reads `NoBridge`, and the rows with it.
    let down = usb(&Snapshot { link_up: false, ..no_slot.clone() });
    assert_eq!(form.lock(Row::SdLog, &down), Some(Lock::NoBridge));

    // A form opened with the link down keeps `NoBridge`, whatever the live view reports.
    let form = Form::open(&down, &kept(""));
    assert_eq!(form.lock(Row::SdLog, &live), Some(Lock::NoBridge));
    assert_eq!(form.lock(Row::SdSpeed, &live), Some(Lock::NoBridge));
}

#[test]
fn form_steps_nothing_when_row_locked() {
    // Link down with the scan stopped locks every bridge row.
    let snapshot = Snapshot { scan: Some(ScanMode::Stopped), ..snapshot(Some(BRIDGE)) };
    let view = usb(&snapshot);
    let mut form = Form::open(&view, &kept(""));
    let before = form.clone();
    let locked: Vec<Row> =
        ROWS.into_iter().filter(|&row| form.lock(row, &view).is_some()).collect();
    assert_eq!(locked.len(), 8, "{locked:?}");

    for row in locked {
        form.step(row, 1);
        form.step(row, -1);
        form.step(row, 1);
    }
    assert_eq!(form, before);

    // Sparse nodes under the even deal, with the planner itself reported.
    let view = usb(&reporting());
    let mut form = Form::open(&view, &kept(""));
    assert_eq!(form.lock(Row::SparseNodes, &view), Some(Lock::EvenDeal));
    form.step(Row::SparseNodes, 1);
    assert_eq!(form.edit().planner, None);
}

#[test]
fn settings_form_seeds_excluded_list_from_saved_settings_when_offline() {
    // No view to read the list in force from, so the saved list stands in for it: an apply with
    // no bridge must not wipe it.
    let text = "excluded-ssids = [\"HomeNet\", \"Pixel 9\"]\n\n\
                [gps]\ndevice-rate-hz = 3\nwait-for-fix = false\n\n\
                [api-keys]\nwdgwars = \"abc123def456\"\n";

    let form = Form::offline(&kept(text));

    assert_eq!(form.excluded(), ["HomeNet", "Pixel 9"]);
    assert_eq!(form.api_keys().wdgwars, "abc123def456");
    assert!(form.remember_bridge(), "remembering is on");
    assert!(!form.wait_for_fix(), "the file does not wait");
    assert_eq!(form.gps_rate(), 3, "the saved rate");
    let edit = form.edit();
    assert_eq!(edit.excluded_ssids, ["HomeNet", "Pixel 9"]);
    assert_eq!(edit.gps_rate, None, "the rate is its own seed");
    assert_eq!(Form::offline(&kept("")).gps_rate(), ubx::DEFAULT_RATE_HZ, "nothing saved");
}

#[test]
fn settings_form_holds_no_bridge_value_when_offline() {
    let form = Form::offline(&kept(""));

    assert_eq!(form.pool(), None);
    assert_eq!(form.planner(), None);
    assert_eq!(form.fan(), None);
    assert_eq!(form.bluetooth(), None);
    assert_eq!(form.wardrive_esp(), None);
    assert_eq!(form.sd_log(), None);
    assert_eq!(form.sd_speed(), None);
    let edit = form.edit();
    assert_eq!((edit.pool, edit.planner, edit.fan, edit.bluetooth), (None, None, None, None));
    assert_eq!((edit.wardrive_esp, edit.sd_log, edit.sd_speed), (None, None, None));
    assert_eq!(edit.gps_rate, None, "no rate");
}
