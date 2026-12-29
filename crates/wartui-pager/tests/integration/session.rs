//! A capture started, steered and stopped as the Pager runs one, over the simulated fleet, on a
//! paused clock.

use std::sync::Arc;
use std::time::Duration;

use jiff::civil::date;
use pagerctl::Buttons;
use tokio::time::timeout;
use wartui_app::disk::testing::FakeDisk;
use wartui_app::session::{MissingSource, Session};
use wartui_app::settings::{Config, Link, Pager, PagerWifiMode, Settings};
use wartui_app::view::View;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::engine::{Snapshot, StopReason};
use wartui_core::gps::Gps;
use wartui_core::position::PositionSource;
use wartui_core::record::HostLink;
use wartui_core::source::SightingFeed;
use wartui_core::space::RESERVE;
use wartui_core::store::open_readonly;
use wartui_pager::capture::{self, Over};
use wartui_pager::source::{Bands, PAGER_BLUETOOTH, PAGER_WIFI, PagerBluetooth, PagerWifi};
use wartui_pager::steer::steer;
use wartui_pager::ui::{Effect, HomeLink, MENU_SETTINGS, OWN_ROWS, Screen, UiState};
use wartui_pager::wording;
use wartui_proto::fleet::ScanMode;
use wartui_proto::plan::ChannelPool;

/// A capture over USB.
const USB: Over = Over::Device(Link::Usb);

/// The longest any wait below may take before the test fails rather than hangs.
const WAIT: Duration = Duration::from_secs(30);

/// Wait for a snapshot `seen` holds for, and return it.
async fn seen(session: &Session, seen: impl FnMut(&Snapshot) -> bool) -> Arc<Snapshot> {
    let mut snapshots = session.snapshots();
    let mut seen = seen;
    timeout(WAIT, snapshots.wait_for(|snapshot| seen(snapshot)))
        .await
        .expect("a snapshot in time")
        .expect("the capture is running")
        .clone()
}

#[tokio::test(start_paused = true)]
async fn session_records_and_stops_capture_when_steered_from_buttons() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let loot = dir.path().join("loot");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let planned = capture::session_config(
        &loot,
        now,
        &Config::default(),
        Over::Simulated,
        false,
        None,
        Vec::new(),
    )
    .expect("the directory is created");
    let path = planned.path.clone();
    assert_eq!(path.parent(), Some(loot.as_path()));
    let link = SimTransport::new(SimConfig { node_count: 3, speed: 60.0, ..SimConfig::default() })
        .start()
        .expect("starting the simulator");
    let session = capture::start(Some(link), None, planned, Settings::default().simulated())
        .map_err(|refused| refused.why)
        .expect("started");

    let snapshot = seen(&session, |s| s.nodes.len() == 3 && s.counters.observations > 0).await;
    assert_eq!(snapshot.pool, Some(ChannelPool::All));

    // Menu, Settings, the pool row, under the Pager's own two, one step on, then A.
    let controls = session.controls();
    let mut ui = UiState::at(Screen::Menu { cursor: MENU_SETTINGS });
    let shown = View::of(&snapshot, Link::Usb);
    let effect = ui.on_button(Buttons::A, Some(&shown));
    steer(&mut ui, effect, &controls, &snapshot, HostLink::Usb);
    // Past the Pager's own rows.
    for _ in 0..OWN_ROWS {
        assert_eq!(ui.on_button(Buttons::DOWN, Some(&shown)), Effect::Redraw);
    }
    assert_eq!(ui.on_button(Buttons::RIGHT, Some(&shown)), Effect::Redraw);
    let effect = ui.on_button(Buttons::A, Some(&shown));
    steer(&mut ui, effect, &controls, &snapshot, HostLink::Usb);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
    seen(&session, |s| s.pool == Some(ChannelPool::Eu)).await;

    let summary = timeout(WAIT, capture::stop(session, &path, Over::Simulated, None, false))
        .await
        .expect("stopped in time");
    assert!(!summary.failed);
    assert_eq!(summary.file, "wartui-2026-12-05-09-20-00.db");
    assert_eq!(summary.path, path, "the Summary's upload sends this capture");
    assert!(summary.written > 0, "rows reached the store: {summary:?}");
    assert!(summary.held.is_empty(), "the simulator holds no port");
    let conn = open_readonly(&path).expect("reopening the capture");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    assert!(ended.is_some(), "a stopped capture closes its capture row out");
}

/// Start a simulated capture of three nodes in `dir`, scanning Bluetooth when `bluetooth`, wait
/// for the bridge to report `mode`, then stop it.
async fn starts_in(dir: &std::path::Path, bluetooth: bool, mode: ScanMode) {
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let planned = capture::session_config(
        dir,
        now,
        &Config::default(),
        Over::Simulated,
        bluetooth,
        None,
        Vec::new(),
    )
    .expect("the directory is created");
    let path = planned.path.clone();
    let link = SimTransport::new(SimConfig { node_count: 3, speed: 60.0, ..SimConfig::default() })
        .start()
        .expect("starting the simulator");
    let session = capture::start(Some(link), None, planned, Settings::default().simulated())
        .map_err(|refused| refused.why)
        .expect("started");
    seen(&session, |s| s.scan == Some(mode)).await;
    let summary = timeout(WAIT, capture::stop(session, &path, Over::Simulated, None, false))
        .await
        .expect("stopped in time");
    assert!(!summary.failed);
    let stats = summary.stats.expect("a clean stop has its stats");
    assert_eq!(stats.scans_bluetooth, bluetooth);
}

#[tokio::test(start_paused = true)]
async fn session_gives_summary_its_reason_when_capture_stopped_itself() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let mut planned = capture::session_config(
        dir.path(),
        now,
        &Config::default(),
        Over::Simulated,
        false,
        None,
        Vec::new(),
    )
    .expect("the directory is created");
    let path = planned.path.clone();
    let disk = FakeDisk::with(RESERVE);
    planned.config.space = Box::new(disk.clone());
    let link = SimTransport::new(SimConfig { node_count: 1, ..SimConfig::default() })
        .start()
        .expect("starting the simulator");
    let session = capture::start(Some(link), None, planned, Settings::default().simulated())
        .map_err(|refused| refused.why)
        .expect("started");
    disk.set(RESERVE - 1);
    let mut snapshots = session.snapshots();
    timeout(WAIT, async { while snapshots.changed().await.is_ok() {} })
        .await
        .expect("the capture ends unasked");

    let summary = timeout(WAIT, capture::stop(session, &path, Over::Simulated, None, false))
        .await
        .expect("stopped in time");
    assert!(!summary.failed);
    assert_eq!(summary.reason, Some(StopReason::LowSpace { free: RESERVE - 1 }));
}

#[tokio::test(start_paused = true)]
async fn session_refuses_start_in_words_when_space_is_under_the_reserve() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let mut planned = capture::session_config(
        dir.path(),
        now,
        &Config::default(),
        Over::Simulated,
        false,
        None,
        Vec::new(),
    )
    .expect("the directory is created");
    planned.config.space = Box::new(FakeDisk::with(96 << 20));
    let path = planned.path.clone();
    let link = SimTransport::new(SimConfig { node_count: 1, ..SimConfig::default() })
        .start()
        .expect("starting the simulator");
    let Err(refused) = capture::start(Some(link), None, planned, Settings::default().simulated())
    else {
        panic!("started with too little space")
    };
    assert_eq!(refused.why, "not enough space: 96 MB free, a capture needs 256 MB to start");
    assert!(!path.exists(), "no capture file is left behind");
}

#[tokio::test(start_paused = true)]
async fn session_scans_wifi_and_bluetooth_when_started_with_bluetooth() {
    let dir = tempfile::tempdir().expect("a temp dir");
    starts_in(dir.path(), true, ScanMode::WifiBluetooth).await;
}

#[tokio::test(start_paused = true)]
async fn session_scans_wifi_only_when_started_without_bluetooth() {
    let dir = tempfile::tempdir().expect("a temp dir");
    starts_in(dir.path(), false, ScanMode::Wifi).await;
}

#[test]
fn session_config_says_file_not_created_when_loot_cannot_be_made() {
    let dir = tempfile::tempdir().expect("a temp dir");
    // A file where the directory would go.
    let blocked = dir.path().join("loot");
    std::fs::write(&blocked, b"").expect("a file");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let refused = capture::session_config(
        &blocked.join("wartui"),
        now,
        &Config::default(),
        Over::Simulated,
        false,
        None,
        Vec::new(),
    )
    .expect_err("refused");
    // The OS's words go to the log, not the screen.
    assert_eq!(refused, "could not create the capture file");
}

#[test]
fn session_config_records_link_and_waits_for_fix_when_over_usb() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let usb =
        capture::session_config(dir.path(), now, &Config::default(), USB, false, None, Vec::new())
            .expect("planned");
    assert!(usb.config.link.is_some());
    assert!(!usb.config.test_data);
    assert!(usb.config.wait_for_fix, "the bridge's receiver can fix");
    let sim = capture::session_config(
        dir.path(),
        now,
        &Config::default(),
        Over::Simulated,
        false,
        None,
        Vec::new(),
    )
    .expect("planned");
    assert!(sim.config.link.is_none());
    assert!(sim.config.test_data);
    assert!(!sim.config.wait_for_fix, "the simulated bridge has no receiver");
}

#[test]
fn session_config_places_by_fallback_when_the_device_has_no_fix() {
    const GGA: &[u8] = b"$GPGGA,123519.00,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*69";
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let receiver = Gps::detached();
    let fallback = Some(receiver.clone());
    let planned = capture::session_config(
        dir.path(),
        now,
        &Config::default(),
        USB,
        true,
        fallback,
        Vec::new(),
    )
    .expect("planned");
    assert_eq!(planned.config.position.resolve(1_000).source, PositionSource::None);
    receiver.feed(GGA, 1_000);
    assert_eq!(planned.config.position.resolve(1_000).source, PositionSource::Gps);
}

#[test]
fn session_config_carries_picked_mode_when_home_picks_bluetooth() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    for bluetooth in [true, false] {
        let planned = capture::session_config(
            dir.path(),
            now,
            &Config::default(),
            USB,
            bluetooth,
            None,
            Vec::new(),
        )
        .expect("planned");
        assert_eq!(planned.config.bluetooth, bluetooth);
    }
}

#[test]
fn session_config_carries_sources_when_given() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let feed = SightingFeed::new(PagerWifi::info(Bands::PreferSixGhz));
    let planned =
        capture::session_config(dir.path(), now, &Config::default(), USB, false, None, vec![feed])
            .expect("planned");
    let ids: Vec<_> = planned.config.sources.iter().map(SightingFeed::id).collect();
    assert_eq!(ids, [PAGER_WIFI]);
    assert_eq!(planned.config.bluetooth_source, None, "the Wi-Fi source takes no Bluetooth");
}

#[test]
fn session_config_names_the_bluetooth_source_when_the_capture_scans_bluetooth() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    for (bluetooth, named) in [(true, Some(PAGER_BLUETOOTH)), (false, None)] {
        let sources = vec![
            SightingFeed::new(PagerWifi::info(Bands::All)),
            SightingFeed::new(PagerBluetooth::info("blue5")),
        ];
        let saved = Config::default();
        let planned =
            capture::session_config(dir.path(), now, &saved, USB, bluetooth, None, sources)
                .expect("planned");
        assert_eq!(planned.config.bluetooth_source, named, "{bluetooth}");
        assert_eq!(planned.config.sources.len(), 2);
    }
}

#[test]
fn over_tells_the_simulator_from_no_device_when_neither_has_a_link() {
    assert_eq!((Over::Simulated.link(), Over::NoDevice.link()), (None, None));
    assert_eq!((Over::Simulated.shown(), Over::Simulated.recorded()), (HostLink::Usb, None));
    assert_eq!(Over::NoDevice.shown(), HostLink::None);
    assert_eq!(Over::NoDevice.recorded(), Some(HostLink::None));
    for link in [Link::Usb, Link::Bluetooth] {
        assert_eq!(Over::Device(link).link(), Some(link));
        assert_eq!(Over::Device(link).recorded(), Some(link.into()));
    }
    // Home's None alone means no device.
    let picked = HomeLink::ALL.map(Over::from);
    assert_eq!(picked, [USB, Over::Device(Link::Bluetooth), Over::NoDevice]);
}

#[test]
fn no_source_names_each_row_that_is_off_when_the_scan_needs_it() {
    let pager = |wifi, bluetooth| Pager { wifi, bluetooth: Some(bluetooth), ..Pager::default() };
    let (off, on) = (Some(PagerWifiMode::Off), Some(PagerWifiMode::AllChannels));
    let wifi = Some(wording::no_source(MissingSource::WifiOrCell));
    let bluetooth = Some(wording::no_source(MissingSource::Bluetooth));
    let cases = [
        // A fresh Pager, whose sources are off.
        (Pager::default(), false, wifi),
        (Pager::default(), true, Some(wording::NO_SOURCES)),
        (pager(off, true), false, wifi),
        (pager(off, true), true, wifi),
        (pager(on, false), true, bluetooth),
        (pager(on, false), false, None),
        (pager(Some(PagerWifiMode::PreferSixGhz), true), true, None),
    ];
    for (pager, scans_bluetooth, said) in cases {
        let refused = capture::no_source(&pager, scans_bluetooth);
        assert_eq!(refused.as_deref(), said, "{pager:?} {scans_bluetooth}");
    }
}

#[test]
fn session_config_plans_a_real_capture_when_there_is_no_device() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let sources = vec![
        SightingFeed::new(PagerWifi::info(Bands::All)),
        SightingFeed::new(PagerBluetooth::info("blue5")),
    ];
    let saved = Config::default();
    let planned = capture::session_config(
        dir.path(),
        now,
        &saved,
        Over::NoDevice,
        true,
        Some(Gps::detached()),
        sources,
    )
    .expect("planned");
    let config = planned.config;
    assert!(!config.test_data, "never the simulator's");
    assert_eq!(config.link, Some(HostLink::None));
    assert_eq!(config.bluetooth_source, Some(PAGER_BLUETOOTH));
    assert_eq!(config.gps_aid_dir, None, "no device's receiver to load it into");
    assert!(config.wait_for_fix, "the USB-A port's receiver can fix");
    // The device's receiver is not in the chain: the USB-A port's is the one source.
    assert!(config.position.bridge_receiver().is_none());
    assert_eq!(config.position.host_receivers().len(), 1);
}

/// Start a capture with no device in `dir` on the feeds `radios` gives, scanning Bluetooth when
/// `bluetooth`, with no wait for a fix.
fn without_device(
    dir: &std::path::Path,
    radios: Vec<SightingFeed>,
    bluetooth: bool,
) -> Result<(Session, std::path::PathBuf), String> {
    let now = date(2026, 12, 5).at(9, 20, 0, 0);
    let mut saved = Config::default();
    saved.gps.wait_for_fix = Some(false);
    let planned =
        capture::session_config(dir, now, &saved, Over::NoDevice, bluetooth, None, radios)
            .expect("the directory is created");
    let path = planned.path.clone();
    capture::start(None, None, planned, Settings::default()).map(|session| (session, path)).map_err(
        |refused| {
            assert!(refused.link.is_none(), "no link to close");
            refused.why
        },
    )
}

#[tokio::test(start_paused = true)]
async fn session_scans_and_stops_over_no_link_when_there_is_no_device() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let feeds = || {
        vec![
            SightingFeed::new(PagerWifi::info(Bands::All)),
            SightingFeed::new(PagerBluetooth::info("blue5")),
        ]
    };
    let radios = feeds();
    let wanted: Vec<_> = radios.iter().map(SightingFeed::scanning).collect();
    let (session, path) = without_device(dir.path(), radios, true).expect("started");
    for mut wanted in wanted {
        timeout(WAIT, wanted.wait_for(|on| *on)).await.expect("in time").expect("the run is on");
    }
    let snapshot = seen(&session, |_| true).await;
    assert!(!snapshot.link_up && snapshot.bridge.is_none());
    let summary = timeout(WAIT, capture::stop(session, &path, Over::NoDevice, None, false))
        .await
        .expect("stopped in time");
    assert!(!summary.failed && summary.held.is_empty(), "{summary:?}");
    let conn = open_readonly(&path).expect("reopening the capture");
    let (link, test_data): (String, bool) = conn
        .query_row("SELECT link, simulated FROM capture", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("capture row");
    assert_eq!((link.as_str(), test_data), ("none", false));
}

#[tokio::test(start_paused = true)]
async fn session_refuses_in_words_when_no_device_and_no_source_for_the_scan() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let wifi = SightingFeed::new(PagerWifi::info(Bands::All));
    for (radios, bluetooth, missing) in [
        (Vec::new(), false, MissingSource::WifiOrCell),
        (vec![wifi], true, MissingSource::Bluetooth),
    ] {
        let why = without_device(dir.path(), radios, bluetooth).map(|_| ()).expect_err("refused");
        assert_eq!(why, wording::no_source(missing));
    }
    let left = std::fs::read_dir(dir.path()).expect("the directory").count();
    assert_eq!(left, 0, "no capture file is left behind");
}

#[tokio::test(start_paused = true)]
async fn session_records_the_link_the_run_is_over_when_it_starts() {
    for (over, kind) in [(Link::Usb, "usb"), (Link::Bluetooth, "bluetooth")] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let now = date(2026, 12, 5).at(9, 20, 0, 0);
        let saved = Config::default();
        let planned = capture::session_config(
            dir.path(),
            now,
            &saved,
            Over::Device(over),
            false,
            None,
            Vec::new(),
        )
        .expect("the directory is created");
        let path = planned.path.clone();
        let link =
            SimTransport::new(SimConfig { node_count: 1, speed: 60.0, ..SimConfig::default() })
                .start()
                .expect("starting the simulator");
        let session = capture::start(Some(link), None, planned, Settings::default().over(over))
            .map_err(|refused| refused.why)
            .expect("started");
        let summary = timeout(WAIT, capture::stop(session, &path, Over::Simulated, None, false))
            .await
            .expect("stopped in time");
        assert!(!summary.failed);
        assert_eq!(summary.left, None);
        let conn = open_readonly(&path).expect("reopening the capture");
        let recorded: String =
            conn.query_row("SELECT link FROM capture", [], |r| r.get(0)).expect("capture row");
        assert_eq!(recorded, kind);
    }
}
