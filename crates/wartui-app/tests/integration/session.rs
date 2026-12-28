//! A capture started, followed and stopped through a session, over the simulated fleet, and the
//! controls a front end steers it with.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::timeout;
use wartui_app::disk::testing::FakeDisk;
use wartui_app::session::{
    Controls, MissingSource, Refusal, Refused, Session, SessionConfig, missing_source,
};
use wartui_app::settings::{Config, Link, Settings, SettingsEdit, SettingsStore};
use wartui_app::view::CaptureStats;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{BridgeCore, DisconnectCause, LinkEvent, LinkHandle, link_pair};
use wartui_core::engine::{Command, Snapshot, StopReason};
use wartui_core::export::{ExportFilter, wigle_csv};
use wartui_core::gps::Gps;
use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, Tier};
use wartui_core::record::{HostLink, SourceId, SourceKind, SourceRadio};
use wartui_core::runtime::HOST_SAMPLE;
use wartui_core::source::{Pushed, Sighting, SightingFeed, SourceInfo, SourceState};
use wartui_core::space::{RESERVE, WARN};
use wartui_core::store::{EndedBy, StoreConfig, StoreError, capture_link, ended_by, open_readonly};
use wartui_core::ubx;
use wartui_proto::bus::{Security, Version};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{BRIDGE_VERSION, BridgeToHost, HostToBridge, Standing, Trial};

use crate::common::{BRIDGE, Fake, OTHER_BRIDGE, snapshot};

/// The longest any wait below may take before the test fails rather than hangs.
const WAIT: Duration = Duration::from_secs(30);

/// A simulated fleet of `nodes`, fast-forwarded so a few seconds cover whole sweeps.
fn fleet(nodes: u8) -> LinkHandle {
    SimTransport::new(SimConfig { node_count: nodes, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator")
}

/// A capture into `db`, with a fixed position so every row is placed.
fn config(db: &Path) -> SessionConfig {
    SessionConfig {
        store: StoreConfig::new(db),
        space: Box::new(FakeDisk::default()),
        notes: None,
        test_data: true,
        link: None,
        position: PositionChain::new(vec![Tier::fixed(0.0, 0.0, None)], DEFAULT_MAX_AGE),
        bluetooth: false,
        wait_for_fix: false,
        record_raw: false,
        recover_deaf: false,
        excluded_ssids: Vec::new(),
        gps_rate_hz: ubx::DEFAULT_RATE_HZ,
        gps_aid_dir: None,
        clock_trusted: false,
        build: None,
        sources: Vec::new(),
        bluetooth_source: None,
    }
}

/// Settings kept in `store`, holding nothing yet, with the bridge `memory` holds.
fn kept(store: &Arc<Fake>, memory: &BridgeMemory) -> Settings {
    Settings::new(Some(store.clone() as Arc<dyn SettingsStore>), Config::default(), memory.clone())
}

/// Wait until `done` holds, checking every simulated tenth of a second.
async fn until(mut done: impl FnMut() -> bool) {
    timeout(WAIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the condition held in time");
}

/// Wait for a snapshot `seen` holds for.
async fn seen(session: &Session, seen: impl FnMut(&Snapshot) -> bool) {
    let mut snapshots = session.snapshots();
    let mut seen = seen;
    timeout(WAIT, snapshots.wait_for(|snapshot| seen(snapshot)))
        .await
        .expect("a snapshot in time")
        .expect("the capture is running");
}

#[tokio::test(start_paused = true)]
async fn session_records_capture_when_simulated_fleet_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let session =
        Session::start(config(&db), fleet(3), None, None, Settings::default()).expect("starting");

    seen(&session, |snapshot| snapshot.nodes.len() == 3 && snapshot.counters.observations > 0)
        .await;
    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert!(end.report.written > 0, "rows reached the store: {:?}", end.report);
    let conn = open_readonly(&db).expect("reopening the capture");
    let stored: i64 =
        conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).expect("counting");
    assert!(stored > 0, "observations reached the disk");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    assert!(ended.is_some(), "a stopped capture closes its capture row out");
}

#[tokio::test(start_paused = true)]
async fn session_asks_host_receivers_for_its_rate_when_capture_starts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let (pinned, searched) = (
        Gps::for_reader(true, true, DEFAULT_MAX_AGE),
        Gps::for_reader(false, false, DEFAULT_MAX_AGE),
    );
    let tiers = vec![
        Tier::receiver(pinned.clone()),
        Tier::receiver(searched.clone()),
        Tier::fixed(0.0, 0.0, None),
    ];
    let config = SessionConfig {
        position: PositionChain::new(tiers, DEFAULT_MAX_AGE),
        gps_rate_hz: 3,
        ..config(&db)
    };
    let session = Session::start(config, fleet(1), None, None, Settings::default()).expect("start");
    for gps in [&pinned, &searched] {
        let wanted = gps.wanted().expect("a rate asked for");
        assert_eq!((wanted.rate_hz, wanted.sky), (3, false));
    }
    session.controls().show_sky(true);
    assert_eq!(searched.wanted().map(|wanted| wanted.sky), Some(true));
    timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn session_records_capture_when_started_on_link_a_session_gave_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    let first = dir.path().join("first.db");
    let session =
        Session::start(config(&first), fleet(3), None, None, Settings::default()).expect("first");
    seen(&session, |snapshot| snapshot.bridge.is_some()).await;
    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");
    assert!(end.bridge.is_some(), "the link still had its device announced");

    // The transport announced this bridge once; the second capture is handed the announcement.
    let db = dir.path().join("second.db");
    let session = Session::start(config(&db), end.link, end.bridge, None, Settings::default())
        .expect("second");
    seen(&session, |snapshot| snapshot.nodes.len() == 3 && snapshot.counters.observations > 0)
        .await;
    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert!(end.report.written > 0, "rows reached the store: {:?}", end.report);
    let conn = open_readonly(&db).expect("reopening the capture");
    let stored: i64 =
        conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).expect("counting");
    assert!(stored > 0, "observations reached the disk");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    assert!(ended.is_some(), "a stopped capture closes its capture row out");
}

#[tokio::test(start_paused = true)]
async fn session_returns_open_link_when_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let session = Session::start(
        config(&dir.path().join("wartui.db")),
        fleet(2),
        None,
        None,
        Settings::default(),
    )
    .expect("starting");
    seen(&session, |snapshot| snapshot.bridge.is_some()).await;

    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    let mut link = end.link.expect("the link comes back");
    link.send_bulk(HostToBridge::GetStatus).expect("the link takes a command");
    let answered = timeout(WAIT, async {
        while let Some(event) = link.recv().await {
            if matches!(event, LinkEvent::Message(BridgeToHost::Status { .. })) {
                return true;
            }
        }
        false
    })
    .await
    .expect("an answer in time");
    assert!(answered, "the simulator answered GetStatus over the returned link");
}

#[tokio::test(start_paused = true)]
async fn session_refuses_start_when_capture_exists() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    std::fs::write(&db, "").expect("a file in the way");

    let refused = Session::start(config(&db), fleet(1), None, None, Settings::default());

    let Err(Refused { reason: Refusal::Store(error), link: Some(link) }) = refused else {
        panic!("started over an existing file")
    };
    assert!(matches!(error, StoreError::Exists(_)), "{error:?}");
    assert_eq!(std::fs::read(&db).expect("still there"), b"", "the file is left alone");
    link.send_bulk(HostToBridge::GetStatus).expect("the link comes back, still open");
}

#[tokio::test(start_paused = true)]
async fn session_refuses_start_when_space_is_under_the_reserve() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let config = SessionConfig { space: Box::new(FakeDisk::with(RESERVE - 1)), ..config(&db) };

    let refused = Session::start(config, fleet(1), None, None, Settings::default());

    let Err(Refused { reason: Refusal::NoSpace { free }, link: Some(link) }) = refused else {
        panic!("started with too little space")
    };
    assert_eq!(free, RESERVE - 1);
    let left = std::fs::read_dir(dir.path()).expect("the directory").count();
    assert_eq!(left, 0, "no capture file is left behind");
    link.send_bulk(HostToBridge::GetStatus).expect("the link comes back, still open");
}

#[tokio::test(start_paused = true)]
async fn session_runs_until_stopped_when_space_is_between_reserve_and_warning() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let config = SessionConfig { space: Box::new(FakeDisk::with(RESERVE)), ..config(&db) };
    let session =
        Session::start(config, fleet(1), None, None, Settings::default()).expect("starting");

    // The first sample says so.
    seen(&session, |snapshot| snapshot.free_bytes == Some(RESERVE)).await;
    tokio::time::sleep(HOST_SAMPLE * 2).await;
    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert_eq!(end.reason, None, "somebody stopped it");
}

#[tokio::test(start_paused = true)]
async fn session_gives_reason_link_and_report_when_capture_ended_itself() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let disk = FakeDisk::with(WARN);
    let config = SessionConfig { space: Box::new(disk.clone()), ..config(&db) };
    let session =
        Session::start(config, fleet(2), None, None, Settings::default()).expect("starting");
    seen(&session, |snapshot| snapshot.counters.observations > 0).await;
    disk.set(RESERVE - 1);
    let mut snapshots = session.snapshots();
    timeout(WAIT, async { while snapshots.changed().await.is_ok() {} })
        .await
        .expect("the capture ends unasked");
    let reason = Some(StopReason::LowSpace { free: RESERVE - 1 });
    assert_eq!(snapshots.borrow().stopping, reason, "the last snapshot says why");

    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert_eq!(end.reason, reason);
    assert!(end.report.written > 0, "{:?}", end.report);
    assert!(end.stats.totals.sightings > 0, "{:?}", end.stats);
    assert_eq!(end.stats, CaptureStats::of(&snapshots.borrow()));
    assert!(end.bridge.is_some(), "the link still had its device announced");
    let link = end.link.expect("the link comes back");
    link.send_bulk(HostToBridge::GetStatus).expect("the link comes back, still open");
    let conn = open_readonly(&db).expect("reopening the capture");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    assert!(ended.is_some(), "the capture is closed out");
}

#[tokio::test(start_paused = true)]
async fn session_gives_bluetooth_stats_when_capture_started_with_bluetooth() {
    for bluetooth in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = SessionConfig { bluetooth, ..config(&dir.path().join("wartui.db")) };
        let session =
            Session::start(config, fleet(3), None, None, Settings::default()).expect("starting");
        seen(&session, |snapshot| {
            snapshot.counters.wifi_observations > 0
                && (!bluetooth || snapshot.counters.ble_observations > 0)
        })
        .await;
        let snapshots = session.snapshots();
        let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

        // The scan has stopped by the last snapshot, which the stats are read from.
        assert_eq!(snapshots.borrow().scan, Some(ScanMode::Stopped));
        assert_eq!(end.stats, CaptureStats::of(&snapshots.borrow()));
        assert_eq!(end.stats.scans_bluetooth, bluetooth);
        assert_eq!(end.stats.totals.bluetooth_sightings > 0, bluetooth, "{:?}", end.stats);
        assert!(end.stats.totals.unique_wifi > 0, "{:?}", end.stats);
        assert!(end.stats.sources.is_empty(), "the fleet alone");
    }
}

#[tokio::test(start_paused = true)]
async fn session_gives_the_state_a_source_ended_in_when_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let info =
        SourceInfo::new(SourceId(2), SourceKind::Phone, SourceRadio::Wifi, "a phone", "6 GHz");
    let feed = SightingFeed::new(info);
    let config =
        SessionConfig { sources: vec![feed.clone()], ..config(&dir.path().join("wartui.db")) };
    let session =
        Session::start(config, fleet(2), None, None, Settings::default()).expect("starting");
    feed.report(SourceState::Refused);
    seen(&session, |snapshot| {
        snapshot.sources.iter().any(|source| source.state == SourceState::Refused)
    })
    .await;
    // As a phone's adapter does: the stop turns the source off, and it says so.
    let mut scanning = feed.scanning();
    let turned_off = tokio::spawn(async move {
        scanning.wait_for(|on| !on).await.expect("the feed is held");
        feed.report(SourceState::Off);
    });

    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    turned_off.await.expect("the source heard the stop");
    let [source] = end.stats.sources.as_slice() else { panic!("{:?}", end.stats) };
    assert_eq!((source.id, source.state), (SourceId(2), SourceState::Refused));
}

/// A phone's feed `id`, hearing with `radio`.
fn feed(id: u32, radio: SourceRadio) -> SightingFeed {
    SightingFeed::new(SourceInfo::new(SourceId(id), SourceKind::Phone, radio, "a phone", "bands"))
}

/// A Wi-Fi sighting heard now.
fn heard() -> Sighting {
    Sighting::Wifi {
        heard_at_ms: jiff::Timestamp::now().as_millisecond(),
        bssid: BRIDGE,
        ssid: b"six".to_vec(),
        security: Security::Wpa3Psk,
        channel: 5,
        freq_mhz: 5975,
        rssi: -60,
        rcoi: None,
    }
}

/// No device: a capture from the host's own sources.
const NO_LINK: Option<LinkHandle> = None;

/// What the capture at `db` holds: its link, whether it was closed out, and its observations.
fn kept_at(db: &Path) -> (Option<HostLink>, bool, i64) {
    let conn = open_readonly(db).expect("reopening the capture");
    let link = capture_link(&conn).expect("the link");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    let rows = conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0));
    (link, ended.is_some(), rows.expect("counting"))
}

/// Record one sighting from `source` in `session`, once its scan has started.
async fn record_one(session: &Session, source: &SightingFeed) {
    let mut scanning = source.scanning();
    timeout(WAIT, scanning.wait_for(|on| *on)).await.expect("in time").expect("the feed is held");
    assert_eq!(source.push(heard(), jiff::Timestamp::now().as_millisecond()), Pushed::Taken);
    seen(session, |snapshot| snapshot.counters.wifi_observations == 1).await;
}

#[tokio::test(start_paused = true)]
async fn session_records_whole_capture_when_started_with_no_link() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let wifi = feed(2, SourceRadio::Wifi);
    // The missing handle settles what is recorded, whatever the configuration says.
    let link = Some(HostLink::Usb);
    let config = SessionConfig { link, sources: vec![wifi.clone()], ..config(&db) };
    let session =
        Session::start(config, NO_LINK, None, None, Settings::default()).expect("starting");
    record_one(&session, &wifi).await;

    let asked = tokio::time::Instant::now();
    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert_eq!(asked.elapsed(), Duration::ZERO, "no device is waited for");
    assert!(end.link.is_none() && end.bridge.is_none());
    assert_eq!((end.reason, end.stats.totals.wifi_sightings), (None, 1));
    assert_eq!(kept_at(&db), (Some(HostLink::None), true, 1));
    // The export asks for no fleet row and no bridge.
    let conn = open_readonly(&db).expect("reopening the capture");
    let fleet: i64 = conn
        .query_row("SELECT COUNT(*) FROM source WHERE kind = 'fleet'", [], |r| r.get(0))
        .expect("counting");
    assert_eq!(fleet, 0);
    let mut csv = Vec::new();
    let summary = wigle_csv(&conn, &ExportFilter::default(), &mut csv, "test").expect("exporting");
    assert_eq!((summary.rows, summary.nodes.len(), summary.sources.len()), (1, 0, 1));
    let csv = String::from_utf8(csv).expect("text");
    assert!(csv.lines().any(|line| line.contains(",six,")), "{csv}");
}

#[tokio::test(start_paused = true)]
async fn session_ends_itself_when_space_runs_short_with_no_link() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let wifi = feed(2, SourceRadio::Wifi);
    let disk = FakeDisk::with(WARN);
    let space = Box::new(disk.clone());
    let config = SessionConfig { space, sources: vec![wifi.clone()], ..config(&db) };
    let session =
        Session::start(config, NO_LINK, None, None, Settings::default()).expect("starting");
    record_one(&session, &wifi).await;

    disk.set(RESERVE - 1);
    let mut snapshots = session.snapshots();
    timeout(WAIT, async { while snapshots.changed().await.is_ok() {} })
        .await
        .expect("the capture ends unasked");
    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert_eq!(end.reason, Some(StopReason::LowSpace { free: RESERVE - 1 }));
    assert_eq!(kept_at(&db), (Some(HostLink::None), true, 1));
    let conn = open_readonly(&db).expect("reopening the capture");
    assert_eq!(ended_by(&conn).expect("the reason"), Some(EndedBy::LowSpace));
}

#[tokio::test(start_paused = true)]
async fn session_runs_on_when_its_only_source_is_refused_with_no_link() {
    // Its state is shown, as beside a device. It ends nothing.
    let dir = tempfile::tempdir().expect("temp dir");
    let wifi = feed(2, SourceRadio::Wifi);
    let config =
        SessionConfig { sources: vec![wifi.clone()], ..config(&dir.path().join("wartui.db")) };
    let session =
        Session::start(config, NO_LINK, None, None, Settings::default()).expect("starting");
    wifi.report(SourceState::Refused);
    seen(&session, |snapshot| snapshot.sources[0].state == SourceState::Refused).await;
    let snapshots = session.snapshots();
    tokio::time::sleep(HOST_SAMPLE * 3).await;
    assert!(snapshots.has_changed().is_ok(), "the capture still publishes");

    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert_eq!(end.stats.sources[0].state, SourceState::Refused);
}

#[tokio::test(start_paused = true)]
async fn session_refuses_start_when_no_link_and_no_source_fits_the_scan() {
    let (wifi, cell) = (SourceRadio::Wifi, SourceRadio::Cellular);
    let bluetooth = SourceRadio::Bluetooth;
    let bt = Some(SourceId(9));
    // The sources, the scan, the source named for Bluetooth, and what is missing.
    type Sources<'a> = &'a [(u32, SourceRadio)];
    let cases: [(Sources<'_>, bool, Option<SourceId>, MissingSource); 6] = [
        (&[], false, None, MissingSource::WifiOrCell),
        (&[], true, None, MissingSource::WifiOrCell),
        (&[(9, bluetooth)], true, bt, MissingSource::WifiOrCell),
        (&[(2, wifi)], true, None, MissingSource::Bluetooth),
        // Present and not named, so nothing would run it.
        (&[(2, cell), (9, bluetooth)], true, None, MissingSource::Bluetooth),
        (&[(2, wifi)], true, Some(SourceId(2)), MissingSource::Bluetooth),
    ];
    for (sources, scan_bluetooth, bluetooth_source, missing) in cases {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = SessionConfig {
            sources: sources.iter().map(|&(id, radio)| feed(id, radio)).collect(),
            bluetooth: scan_bluetooth,
            bluetooth_source,
            ..config(&dir.path().join("wartui.db"))
        };

        let refused = Session::start(config, NO_LINK, None, None, Settings::default());

        let Err(Refused { reason: Refusal::NoSource(found), link: None }) = refused else {
            panic!("started with {sources:?}")
        };
        assert_eq!(found, missing, "{sources:?}");
        let left = std::fs::read_dir(dir.path()).expect("the directory").count();
        assert_eq!(left, 0, "no capture file is left behind");
    }
}

#[test]
fn missing_source_names_nothing_when_sources_fit_the_scan() {
    let (wifi, cell) = (SourceRadio::Wifi, SourceRadio::Cellular);
    let bluetooth = SourceRadio::Bluetooth;
    assert_eq!(missing_source([wifi], false), None);
    assert_eq!(missing_source([cell], false), None, "cells alone are a scan");
    assert_eq!(missing_source([bluetooth, cell], true), None);
    assert_eq!(missing_source([bluetooth], false), Some(MissingSource::WifiOrCell));
}

#[tokio::test(start_paused = true)]
async fn session_refuses_start_when_link_dropped_after_incompatible_ready() {
    // The handle no longer reaches the bridge, and still knows it is one this host cannot read.
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let (mut link, plumbing) = link_pair();
    let version = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
    let core = BridgeCore {
        mac: BRIDGE,
        image: None,
        version,
        trial: Trial::Settled,
        uptime_ms: 400,
        standing: Standing::of(version, BRIDGE_VERSION, false),
    };
    plumbing.events.send(LinkEvent::Incompatible { core, fresh: true }).await.expect("read");
    let reason = "the device disconnected".to_owned();
    let down = LinkEvent::Disconnected { reason, cause: DisconnectCause::Other };
    plumbing.events.send(down).await.expect("read");
    link.recv().await.expect("the unread `Ready`");
    link.recv().await.expect("the drop");
    assert_eq!(link.reached(), None);

    let refused = Session::start(config(&db), link, None, None, Settings::default());

    let Err(Refused { reason: Refusal::Incompatible(refused), .. }) = refused else {
        panic!("started over a device known to be incompatible")
    };
    assert_eq!(refused, core);
    assert!(!db.exists(), "no capture file is left behind");
}

#[tokio::test(start_paused = true)]
async fn session_refuses_start_when_announced_bridge_is_incompatible() {
    // A front end waited on the link, and its `Ready` was one this host reads only for its core.
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let (mut link, plumbing) = link_pair();
    let version = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
    let core = BridgeCore {
        mac: BRIDGE,
        image: None,
        version,
        trial: Trial::Settled,
        uptime_ms: 400,
        standing: Standing::of(version, BRIDGE_VERSION, false),
    };
    plumbing.compatibility.heard(&core);
    plumbing.events.send(LinkEvent::Incompatible { core, fresh: true }).await.expect("read");
    link.recv().await.expect("the unread `Ready`");

    // Too little space as well: the device is the first reason given.
    let config = SessionConfig { space: Box::new(FakeDisk::with(0)), ..config(&db) };
    let refused = Session::start(config, link, None, None, Settings::default());

    let Err(Refused { reason: Refusal::Incompatible(refused), link: Some(link) }) = refused else {
        panic!("started over an incompatible device")
    };
    assert_eq!(refused, core);
    assert!(!db.exists(), "no capture file is left behind");
    link.send_bulk(HostToBridge::Identify).expect("the link comes back, still open");
}

#[tokio::test(start_paused = true)]
async fn session_saves_link_when_bridge_announces_itself() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Fake::empty();
    let settings = kept(&store, &BridgeMemory::default()).over(Link::Bluetooth);
    let session =
        Session::start(config(&dir.path().join("wartui.db")), fleet(1), None, None, settings)
            .expect("starting");

    // No front end calls anything: the session follows the capture on its own.
    until(|| store.text().is_some()).await;

    assert_eq!(store.config().bridge.link, Some(Link::Bluetooth));
    assert!(store.text().unwrap_or_default().contains("link = \"bluetooth\""));
    timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn session_saves_bridge_once_when_transport_remembers_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let session = Session::start(
        config(&dir.path().join("wartui.db")),
        fleet(1),
        None,
        None,
        kept(&store, &memory),
    )
    .expect("starting");
    seen(&session, |snapshot| snapshot.bridge.is_some()).await;
    assert_eq!(store.saves(), 0, "nothing changed, nothing written");

    memory.remember_on(OTHER_BRIDGE, None); // As a transport does on connecting.
    until(|| store.saves() > 0).await;
    // Several snapshots later, still the one save.
    tokio::time::sleep(Duration::from_secs(2)).await;

    assert_eq!(store.saves(), 1, "saved once, not every snapshot");
    assert_eq!(store.config().bridge.mac, Some(OTHER_BRIDGE));
    timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn session_saves_announced_bridge_when_remembering_is_on_and_holds_none() {
    // The remember switch turned on after the link connected, so the transport remembered nothing.
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let announced = snapshot(Some(BRIDGE)).bridge;
    let session = Session::start(
        config(&dir.path().join("wartui.db")),
        fleet(1),
        announced,
        None,
        kept(&store, &memory),
    )
    .expect("starting");

    until(|| store.text().is_some()).await;
    assert_eq!(store.config().bridge.mac, Some(BRIDGE));
    assert_eq!(memory.recall(), Some(BRIDGE));
    timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn session_keeps_remembered_bridge_when_another_is_announced() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Fake::empty();
    let memory = BridgeMemory::holding(Some(OTHER_BRIDGE));
    let announced = snapshot(Some(BRIDGE)).bridge;
    let session = Session::start(
        config(&dir.path().join("wartui.db")),
        fleet(1),
        announced,
        None,
        kept(&store, &memory),
    )
    .expect("starting");

    until(|| store.text().is_some()).await;
    assert_eq!(store.config().bridge.mac, Some(OTHER_BRIDGE));
    assert_eq!(memory.recall(), Some(OTHER_BRIDGE));
    timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");
}

/// A snapshot whose receiver is the bridge's when `via_bridge`, else a host port's.
fn receiver(via_bridge: bool) -> Snapshot {
    let mut snapshot = snapshot(None);
    let mut gps = Gps::bridged(DEFAULT_MAX_AGE).view();
    gps.via_bridge = via_bridge;
    snapshot.gps = Some(gps);
    snapshot
}

#[test]
fn session_asks_for_sky_lists_when_shown_and_receiver_is_the_bridges() {
    let bridge = receiver(true);
    let (tx, mut rx) = mpsc::channel(4);
    let controls = Controls::new(tx, Settings::default(), Vec::new());
    controls.follow(&bridge);
    assert!(rx.try_recv().is_err(), "hidden from the start: the engine's default");

    controls.show_sky(true);
    controls.follow(&bridge);
    assert_eq!(rx.try_recv(), Ok(Command::SetGpsSky(true)));
    controls.follow(&bridge);
    assert!(rx.try_recv().is_err(), "once per change");

    controls.show_sky(false);
    controls.follow(&bridge);
    assert_eq!(rx.try_recv(), Ok(Command::SetGpsSky(false)));
    controls.follow(&bridge);
    assert!(rx.try_recv().is_err());
}

#[test]
fn session_asks_for_no_sky_lists_when_receiver_is_a_host_port_or_sky_hidden() {
    let (tx, mut rx) = mpsc::channel(4);
    let controls = Controls::new(tx, Settings::default(), Vec::new());
    controls.follow(&receiver(true));
    assert!(rx.try_recv().is_err(), "nothing shows the sky");

    controls.show_sky(true);
    controls.follow(&receiver(false));
    assert!(rx.try_recv().is_err(), "the device's receiver is not the one shown");

    // The receiver read turns to the bridge's while the sky shows, and back.
    controls.follow(&receiver(true));
    assert_eq!(rx.try_recv(), Ok(Command::SetGpsSky(true)));
    controls.follow(&receiver(false));
    assert_eq!(rx.try_recv(), Ok(Command::SetGpsSky(false)));
}

#[test]
fn controls_retry_sky_lists_when_command_queue_is_full() {
    let bridge = receiver(true);
    let (tx, mut rx) = mpsc::channel(1);
    tx.try_send(Command::StopScan).expect("room for one");
    let controls = Controls::new(tx, Settings::default(), Vec::new());
    controls.show_sky(true);

    controls.follow(&bridge);
    assert_eq!(rx.try_recv(), Ok(Command::StopScan), "the full queue took nothing more");
    assert!(rx.try_recv().is_err());
    controls.follow(&bridge);
    assert_eq!(rx.try_recv(), Ok(Command::SetGpsSky(true)));
}

#[test]
fn controls_set_host_receivers_rate_when_rate_row_moves() {
    let host = Gps::for_reader(false, false, DEFAULT_MAX_AGE);
    let (tx, mut rx) = mpsc::channel(4);
    let controls = Controls::new(tx, Settings::default(), vec![host.clone()]);
    let unmoved = SettingsEdit::default();
    controls.apply(&unmoved, &receiver(false)).expect("room");
    assert_eq!(host.wanted(), None, "an unmoved row asks nothing of the receiver");

    let moved = SettingsEdit { gps_rate: Some(2), ..SettingsEdit::default() };
    controls.apply(&moved, &receiver(false)).expect("room");
    assert_eq!(rx.try_recv(), Ok(Command::SetGpsRate(2)), "the device's receiver too");
    assert_eq!(host.wanted().map(|wanted| wanted.rate_hz), Some(2));
}

#[test]
fn controls_set_host_receivers_rate_nowhere_when_command_queue_is_full() {
    let host = Gps::for_reader(false, false, DEFAULT_MAX_AGE);
    let (tx, _rx) = mpsc::channel(1);
    tx.try_send(Command::StopScan).expect("room for one");
    let controls = Controls::new(tx, Settings::default(), vec![host.clone()]);
    let moved = SettingsEdit { gps_rate: Some(2), ..SettingsEdit::default() };
    assert!(controls.apply(&moved, &receiver(false)).is_err());
    assert_eq!(host.wanted(), None, "nothing applied, nothing asked");
}

#[test]
fn controls_ask_host_receivers_for_sky_when_shown() {
    let host = Gps::for_reader(false, false, DEFAULT_MAX_AGE);
    host.want_rate(5);
    let (tx, _rx) = mpsc::channel(4);
    let controls = Controls::new(tx, Settings::default(), vec![host.clone()]);
    controls.show_sky(true);
    assert_eq!(host.wanted().map(|wanted| wanted.sky), Some(true));
    controls.show_sky(false);
    assert_eq!(host.wanted().map(|wanted| wanted.sky), Some(false));
}

#[test]
fn controls_report_busy_when_command_queue_is_full() {
    let (tx, mut rx) = mpsc::channel(1);
    let controls = Controls::new(tx, Settings::default(), Vec::new());
    assert_eq!(controls.command(Command::StopScan), Ok(()));

    assert!(controls.command(Command::FormatSd).is_err(), "the queue is full");

    assert_eq!(rx.try_recv(), Ok(Command::StopScan));
    assert!(rx.try_recv().is_err(), "the refused command went nowhere");
    drop(rx);
    assert!(controls.command(Command::StopScan).is_err(), "and a stopped engine takes none");
}
