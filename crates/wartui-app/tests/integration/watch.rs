//! A bridge watched with no capture, over the simulated fleet and a scripted link, and a capture
//! started on the link a watch gave back.

use std::path::Path;
use std::time::Duration;

use tokio::time::timeout;
use wartui_app::disk::testing::FakeDisk;
use wartui_app::session::{Session, SessionConfig};
use wartui_app::settings::{Config, Link, Settings, SettingsEdit};
use wartui_app::view::{ScanShown, View};
use wartui_app::watch::Watch;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{LinkEvent, LinkHandle, LinkPlumbing, link_pair};
use wartui_core::engine::{Command, Snapshot, StoreStats};
use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, Tier};
use wartui_core::record::HostLink;
use wartui_core::store::{StoreConfig, open_readonly};
use wartui_core::ubx;
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{BridgeToHost, HostToBridge, PowerOutcome, QueueStats, RadioLinkStats};
use wartui_proto::plan::{ChannelPool, PlanSettings};

use crate::common::{BRIDGE, snapshot};

/// The longest any wait below may take before the test fails rather than hangs.
const WAIT: Duration = Duration::from_secs(30);

/// A simulated fleet of `nodes`, fast-forwarded so a few seconds cover whole sweeps.
fn fleet(nodes: u8) -> LinkHandle {
    SimTransport::new(SimConfig { node_count: nodes, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator")
}

/// A fixed position, so a capture places every row.
fn position() -> PositionChain {
    PositionChain::new(vec![Tier::fixed(0.0, 0.0, None)], DEFAULT_MAX_AGE)
}

/// A watch over `link`, under the simulator's terms: no link kind, nothing announced, no health.
fn start(link: LinkHandle, settings: Settings) -> Watch {
    Watch::start(link, None, None, position(), None, settings)
}

/// A capture into `db`, as a session's tests start one.
fn config(db: &Path) -> SessionConfig {
    SessionConfig {
        store: StoreConfig::new(db),
        space: Box::new(FakeDisk::default()),
        notes: None,
        test_data: true,
        link: None,
        position: position(),
        wait_for_fix: false,
        record_raw: false,
        recover_deaf: false,
        excluded_ssids: Vec::new(),
        gps_rate_hz: ubx::DEFAULT_RATE_HZ,
        gps_aid_dir: None,
        clock_trusted: false,
        bluetooth: false,
        build: None,
        sources: Vec::new(),
        bluetooth_source: None,
    }
}

/// Wait for a snapshot of `watch` that `seen` holds for, and return it.
async fn seen(watch: &Watch, mut seen: impl FnMut(&Snapshot) -> bool) -> Snapshot {
    let mut snapshots = watch.snapshots();
    let snapshot = timeout(WAIT, snapshots.wait_for(|snapshot| seen(snapshot)))
        .await
        .expect("a snapshot in time")
        .expect("the watch is running");
    Snapshot::clone(&snapshot)
}

/// Wait for a snapshot of `session` that `seen` holds for.
async fn seen_session(session: &Session, mut seen: impl FnMut(&Snapshot) -> bool) {
    let mut snapshots = session.snapshots();
    timeout(WAIT, snapshots.wait_for(|snapshot| seen(snapshot)))
        .await
        .expect("a snapshot in time")
        .expect("the capture is running");
}

/// A `Status` reporting the planner in `scan`.
fn status(scan: ScanMode) -> LinkEvent {
    LinkEvent::Message(BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 1_000,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::All,
        planner: PlanSettings::DEFAULT,
        scan,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: Default::default(),
        health: Default::default(),
    })
}

/// The bridge announcing itself on a scripted link.
async fn announce(plumbing: &LinkPlumbing) {
    let info = snapshot(Some(BRIDGE)).bridge.expect("an announced device");
    plumbing.events.send(LinkEvent::Connected(info)).await.expect("the link reads");
}

/// Every command queued for the bridge right now, urgent first.
fn queued(plumbing: &mut LinkPlumbing) -> Vec<HostToBridge> {
    std::iter::from_fn(|| plumbing.commands.try_recv()).collect()
}

#[tokio::test(start_paused = true)]
async fn watch_shows_idle_nodes_when_scan_is_stopped() {
    let watch = start(fleet(3), Settings::default());

    let snapshot = seen(&watch, |snapshot| {
        snapshot.nodes.len() == 3 && snapshot.scan == Some(ScanMode::Stopped)
    })
    .await;

    let view = View::of(&snapshot, Link::Usb);
    assert_eq!(view.fleet.scan, ScanShown::Stopped);
    assert_eq!(view.nodes.len(), 3);
    assert_eq!(view.totals.sightings, 0, "{:?}", view.totals);
    assert_eq!(view.totals.stored, 0);
    assert_eq!((view.totals.unique_wifi, view.totals.unique_bluetooth), (0, 0));
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn watch_creates_no_file_when_bridge_is_idle() {
    let watch = start(fleet(3), Settings::default());

    let snapshot = seen(&watch, |snapshot| snapshot.counters.heartbeats > 0).await;

    assert_eq!(snapshot.store, StoreStats::default(), "nothing written");
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn watch_stops_the_scan_when_bridge_is_found_scanning() {
    let (link, mut plumbing) = link_pair();
    let watch = start(link, Settings::default());
    announce(&plumbing).await;
    plumbing.events.send(status(ScanMode::Wifi)).await.expect("the link reads");

    let stopped = timeout(WAIT, async {
        loop {
            match plumbing.commands.recv().await {
                Some(HostToBridge::StopScan) => break,
                Some(_) => {}
                None => panic!("the link closed"),
            }
        }
    })
    .await;
    assert!(stopped.is_ok(), "a scan found running is stopped");

    // The bridge says it is still scanning, as a scan started from elsewhere would.
    plumbing.events.send(status(ScanMode::Wifi)).await.expect("the link reads");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut later = queued(&mut plumbing);
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
    later.extend(queued(&mut plumbing));

    assert!(!later.contains(&HostToBridge::StopScan), "stopped once: {later:?}");
}

#[tokio::test(start_paused = true)]
async fn watch_leaves_scan_alone_when_it_starts_after_bridge_was_found_stopped() {
    let (link, mut plumbing) = link_pair();
    let watch = start(link, Settings::default());
    announce(&plumbing).await;
    plumbing.events.send(status(ScanMode::Stopped)).await.expect("the link reads");
    tokio::time::sleep(Duration::from_secs(1)).await;

    // Started from elsewhere on the same connection: a phone's session, or another host.
    plumbing.events.send(status(ScanMode::Wifi)).await.expect("the link reads");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut sent = queued(&mut plumbing);
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
    sent.extend(queued(&mut plumbing));

    assert!(!sent.contains(&HostToBridge::StopScan), "the later scan runs: {sent:?}");
}

#[tokio::test(start_paused = true)]
async fn watch_applies_pool_when_edit_moves_it() {
    let watch = start(fleet(2), Settings::default());
    let snapshot = seen(&watch, |snapshot| snapshot.pool == Some(ChannelPool::All)).await;

    let edit = SettingsEdit { pool: Some(ChannelPool::Us), ..SettingsEdit::default() };
    watch.controls().apply(&edit, &snapshot).expect("the engine takes it");

    seen(&watch, |snapshot| snapshot.pool == Some(ChannelPool::Us)).await;
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn watch_power_cycles_node_when_commanded() {
    let watch = start(fleet(2), Settings::default());
    let snapshot = seen(&watch, |snapshot| snapshot.nodes.len() == 2).await;
    let slot = snapshot.nodes[0].state.slot;

    watch.controls().command(Command::PowerCycle { slot }).expect("the engine takes it");

    let snapshot = seen(&watch, |snapshot| snapshot.power_answer.is_some()).await;
    let answer = snapshot.power_answer.expect("an answer");
    assert_eq!((answer.slot, answer.outcome), (slot, PowerOutcome::Done));
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn watch_opens_pairing_when_commanded() {
    let (link, mut plumbing) = link_pair();
    let watch = start(link, Settings::default());
    announce(&plumbing).await;

    watch.controls().command(Command::OpenPairing).expect("the engine takes it");

    let next = timeout(WAIT, async {
        while let Some(command) = plumbing.commands.recv().await {
            if command == HostToBridge::OpenPairing {
                return plumbing.commands.recv().await;
            }
        }
        None
    })
    .await
    .expect("sent in time");
    // The `Status` behind it shows the window open.
    assert_eq!(next, Some(HostToBridge::GetStatus));
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn watch_shows_saved_excluded_ssids_when_started() {
    let (link, _plumbing) = link_pair();
    let saved = Config { excluded_ssids: vec!["home".to_owned()], ..Config::default() };
    let watch = start(link, Settings::new(None, saved, BridgeMemory::default()));

    // The channel's first snapshot, before the engine has run.
    assert_eq!(watch.snapshots().borrow().excluded_ssids, ["home"]);
    timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
}

#[tokio::test(start_paused = true)]
async fn watch_gives_link_back_with_announcement_when_stopped() {
    let watch = start(fleet(2), Settings::default());
    seen(&watch, |snapshot| snapshot.bridge.is_some()).await;

    let end = timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");

    assert!(end.bridge.is_some(), "the link still had its device announced");
    let mut link = end.link;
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
async fn watch_leaves_link_caught_up_when_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dir.path().join("wartui.db");
    let watch =
        Watch::start(fleet(3), Some(HostLink::Usb), None, position(), None, Settings::default());
    seen(&watch, |snapshot| snapshot.nodes.len() == 3 && snapshot.counters.heartbeats > 30).await;
    // Long enough that a link nobody read would hold a backlog of heartbeats.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let end = timeout(WAIT, watch.stop()).await.expect("stopped in time").expect("no panic");
    let mut link = end.link;

    // What waits in the link now, before the paused clock moves: a backlog the session would read.
    let mut waiting = 0;
    while let Ok(Some(_)) = timeout(Duration::ZERO, link.recv()).await {
        waiting += 1;
    }
    // Room for a few frames in flight at the stop; a link left unread over this span holds ~1,800.
    assert!(waiting <= 16, "the watch left {waiting} events unread");

    let session =
        Session::start(config(&db), link, end.bridge, None, Settings::default()).expect("starting");
    seen_session(&session, |snapshot| {
        snapshot.nodes.len() == 3 && snapshot.counters.observations > 0
    })
    .await;
    let end = timeout(WAIT, session.stop()).await.expect("stopped in time").expect("no panic");

    assert!(end.report.written > 0, "rows reached the store: {:?}", end.report);
    let conn = open_readonly(&db).expect("reopening the capture");
    let stored: i64 =
        conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).expect("counting");
    assert!(stored > 0, "observations reached the disk");
}
