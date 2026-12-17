//! A capture that ends itself when its disk runs short, through the runtime: on the simulated fleet
//! for a device that answers the stop, and on a bare link for one that does not.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{BridgeInfo, LinkHandle, LinkPlumbing, link_pair};
use wartui_core::engine::{Command, EngineConfig, FleetEngine, Snapshot, StopReason, StoreStats};
use wartui_core::runtime::{Ended, HOST_SAMPLE, QUIT_WAIT, drive, now, watch as show};
use wartui_core::space::{FreeSpace, RESERVE, WARN};
use wartui_core::store::{CaptureInfo, EndedBy, Store, StoreConfig, ended_by, open_readonly};
use wartui_proto::bus::NodeBoard;
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{BRIDGE_VERSION, HostToBridge, LoopPhase, Trial};
use wartui_proto::reset::ResetCause;

/// The longest any wait below may take before the test fails rather than hangs.
const WAIT: Duration = Duration::from_secs(30);

/// Plenty: no capture warns or stops at it.
const ROOM: u64 = 10 * WARN;

/// A disk whose free space the test sets. Its clones are the one disk.
#[derive(Debug, Clone)]
struct Disk(Arc<AtomicU64>);

impl Disk {
    fn with(free: u64) -> Self {
        Self(Arc::new(AtomicU64::new(free)))
    }

    fn set(&self, free: u64) {
        self.0.store(free, Ordering::Relaxed);
    }
}

impl FreeSpace for Disk {
    fn free_bytes(&mut self) -> Option<u64> {
        Some(self.0.load(Ordering::Relaxed))
    }
}

/// A capture under way, and what steers and shows it.
struct Capture {
    task: JoinHandle<Ended>,
    stop: oneshot::Sender<()>,
    snapshots: watch::Receiver<Arc<Snapshot>>,
    _commands: mpsc::Sender<Command>,
}

/// Drive a capture into `path` over `link`, on `disk`.
fn capture(path: &Path, link: LinkHandle, announced: Option<BridgeInfo>, disk: &Disk) -> Capture {
    start(&StoreConfig::new(path), link, announced, Some(Box::new(disk.clone())))
}

/// Drive a capture into `store` over `link`, its free space read through `space`.
fn start(
    store: &StoreConfig,
    link: LinkHandle,
    announced: Option<BridgeInfo>,
    space: Option<Box<dyn FreeSpace>>,
) -> Capture {
    let started = now();
    let store =
        Store::create(store, &CaptureInfo::default(), started.unix_ms).expect("creating the store");
    let engine = FleetEngine::new(EngineConfig { auto_start: true, ..Default::default() }, started);
    let (snapshot_tx, snapshots) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop, stop_rx) = oneshot::channel();
    let (commands, command_rx) = mpsc::channel(4);
    let task = tokio::spawn(async move {
        let mut link = link;
        drive(
            &mut link,
            announced,
            store,
            engine,
            snapshot_tx,
            command_rx,
            stop_rx,
            None,
            space,
            Vec::new(),
        )
        .await
    });
    Capture { task, stop, snapshots, _commands: commands }
}

/// The end of `capture`, which ends in time.
async fn ended(capture: JoinHandle<Ended>) -> Ended {
    timeout(WAIT, capture).await.expect("ended in time").expect("no panic")
}

/// Whether the capture at `path` has its end time, and the reason it keeps.
fn closed_out(path: &Path) -> (bool, Option<EndedBy>) {
    let conn = open_readonly(path).expect("reopening the capture");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    (ended.is_some(), ended_by(&conn).expect("the reason"))
}

fn fleet() -> LinkHandle {
    SimTransport::new(SimConfig { node_count: 2, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator")
}

/// A device that has announced itself, on a link whose other end the test holds: it answers
/// nothing, so a stop waits out [`QUIT_WAIT`].
fn device() -> BridgeInfo {
    BridgeInfo {
        mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
        fw_version: "0.1.0".to_owned(),
        reset_cause: ResetCause::PowerOn,
        last_phase: LoopPhase::Unknown,
        uptime_ms: 1_000,
        node_board: NodeBoard::NoCarrier,
        radio: None,
        image: None,
        version: BRIDGE_VERSION,
        trial: Trial::Settled,
    }
}

/// How many stops the host sent the device so far, read off the link.
fn stops_sent(plumbing: &mut LinkPlumbing) -> usize {
    std::iter::from_fn(|| plumbing.commands.try_recv())
        .filter(|command| matches!(command, HostToBridge::StopScan))
        .count()
}

#[tokio::test(start_paused = true)]
async fn drive_stops_scan_and_closes_out_when_space_runs_short() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let disk = Disk::with(ROOM);
    let mut capture = capture(&path, fleet(), None, &disk);
    timeout(WAIT, capture.snapshots.wait_for(|s| s.scan == Some(ScanMode::Wifi)))
        .await
        .expect("in time")
        .expect("running");
    disk.set(RESERVE - 1);

    let end = ended(capture.task).await;

    let reason = StopReason::LowSpace { free: RESERVE - 1 };
    assert_eq!(end.reason, Some(reason));
    assert!(end.report.written > 0, "{:?}", end.report);
    let last = capture.snapshots.borrow().clone();
    assert_eq!(last.stopping, Some(reason));
    assert_eq!(last.free_bytes, Some(RESERVE - 1));
    assert_eq!(last.scan, Some(ScanMode::Stopped), "the device was told to stop, and said so");
    assert_eq!(closed_out(&path), (true, Some(EndedBy::LowSpace)));
    // Nobody asked it to.
    drop(capture.stop);
}

#[tokio::test(start_paused = true)]
async fn drive_ends_and_closes_out_when_a_write_finds_the_disk_full() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    // The page cap makes SQLite answer SQLITE_FULL, as a full disk does. Nothing reads the free
    // space, so the failed write alone ends it.
    let mut store = StoreConfig::new(&path);
    store.batch_rows = 8;
    store.batch_interval = Duration::from_millis(10);
    store.max_pages = Some(64);
    let capture = start(&store, fleet(), None, None);
    // The writer runs on the real clock, which the paused one outruns, so each turn gives it some.
    let began = std::time::Instant::now();
    while !capture.task.is_finished() {
        assert!(began.elapsed() < WAIT, "{:?}", capture.snapshots.borrow().store);
        std::thread::sleep(Duration::from_millis(1));
        sleep(HOST_SAMPLE).await;
    }

    let end = ended(capture.task).await;

    assert_eq!(end.reason, Some(StopReason::DiskFull));
    assert!(end.report.failed > 0, "{:?}", end.report);
    assert_eq!(closed_out(&path), (true, Some(EndedBy::DiskFull)));
}

#[tokio::test(start_paused = true)]
async fn drive_keeps_running_when_space_is_at_the_reserve() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let capture = capture(&path, fleet(), None, &Disk::with(RESERVE));
    sleep(HOST_SAMPLE * 3).await;

    assert!(!capture.task.is_finished());
    capture.stop.send(()).expect("the capture is still running");
    assert_eq!(ended(capture.task).await.reason, None);
    assert_eq!(closed_out(&path), (true, None));
}

#[tokio::test(start_paused = true)]
async fn drive_ends_at_once_when_space_runs_short_with_link_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    // Nothing has announced itself, and nothing will.
    let (link, mut plumbing) = link_pair();
    let started = Instant::now();
    let capture = capture(&path, link, None, &Disk::with(0));

    let end = ended(capture.task).await;

    assert_eq!(started.elapsed(), Duration::ZERO, "the first sample ends it, with no wait");
    assert_eq!(end.reason, Some(StopReason::LowSpace { free: 0 }));
    assert_eq!(closed_out(&path), (true, Some(EndedBy::LowSpace)));
    assert_eq!(stops_sent(&mut plumbing), 0, "nobody to tell");
}

#[tokio::test(start_paused = true)]
async fn drive_ends_once_with_its_reason_when_quit_arrives_during_its_own_stop() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let (link, mut plumbing) = link_pair();
    let disk = Disk::with(ROOM);
    let started = Instant::now();
    let mut capture = capture(&path, link, Some(device()), &disk);
    sleep(Duration::from_secs(1)).await;
    disk.set(RESERVE - 1);
    timeout(WAIT, capture.snapshots.wait_for(|s| s.stopping.is_some()))
        .await
        .expect("in time")
        .expect("running");
    sleep_until(started + HOST_SAMPLE + QUIT_WAIT / 2).await;
    capture.stop.send(()).expect("the capture is still stopping");

    let end = ended(capture.task).await;

    assert_eq!(started.elapsed(), HOST_SAMPLE + QUIT_WAIT, "the quit did not start the wait over");
    assert_eq!(end.reason, Some(StopReason::LowSpace { free: RESERVE - 1 }));
    assert_eq!(closed_out(&path), (true, Some(EndedBy::LowSpace)));
    assert_eq!(stops_sent(&mut plumbing), 1);
}

#[tokio::test(start_paused = true)]
async fn drive_gives_no_reason_when_quit_started_before_space_ran_short() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let (link, _plumbing) = link_pair();
    let disk = Disk::with(ROOM);
    let started = Instant::now();
    let capture = capture(&path, link, Some(device()), &disk);
    sleep_until(started + HOST_SAMPLE - QUIT_WAIT / 2).await;
    capture.stop.send(()).expect("the capture is still running");
    sleep(Duration::from_millis(1)).await;
    // The sample at `HOST_SAMPLE` falls inside the wait for the device, and the last one after it.
    disk.set(0);

    let end = ended(capture.task).await;

    assert_eq!(started.elapsed(), HOST_SAMPLE + QUIT_WAIT / 2);
    assert_eq!(end.reason, None);
    let last = capture.snapshots.borrow().clone();
    assert_eq!((last.free_bytes, last.stopping), (Some(0), None));
    assert_eq!(closed_out(&path), (true, None));
}

#[tokio::test(start_paused = true)]
async fn drive_gives_no_reason_when_quit_with_link_down_and_last_sample_reads_short() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let (link, _plumbing) = link_pair();
    let disk = Disk::with(ROOM);
    let capture = capture(&path, link, None, &disk);
    sleep(Duration::from_secs(1)).await;
    disk.set(0);
    capture.stop.send(()).expect("the capture is still running");

    assert_eq!(ended(capture.task).await.reason, None);
    assert_eq!(closed_out(&path), (true, None));
}

#[tokio::test(start_paused = true)]
async fn drive_gives_no_reason_when_link_closes_and_last_sample_reads_short() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let (link, plumbing) = link_pair();
    let disk = Disk::with(ROOM);
    let capture = capture(&path, link, Some(device()), &disk);
    sleep(Duration::from_secs(1)).await;
    disk.set(0);
    drop(plumbing);

    assert_eq!(ended(capture.task).await.reason, None);
    assert_eq!(closed_out(&path), (true, None));
}

#[tokio::test(start_paused = true)]
async fn watch_runs_on_when_nothing_reads_its_disk() {
    let (mut link, plumbing) = link_pair();
    let engine = FleetEngine::new(EngineConfig::default(), now());
    let (snapshot_tx, snapshots) =
        watch::channel(Arc::new(engine.snapshot(now(), StoreStats::default())));
    let (stop, stop_rx) = oneshot::channel();
    let (_commands, command_rx) = mpsc::channel(4);
    let watching = tokio::spawn(async move {
        show(&mut link, Some(device()), engine, snapshot_tx, command_rx, stop_rx, None).await;
    });
    sleep(HOST_SAMPLE * 2).await;
    assert!(!watching.is_finished());
    stop.send(()).expect("still watching");
    watching.await.expect("no panic");
    let last = snapshots.borrow().clone();
    assert_eq!((last.free_bytes, last.stopping), (None, None));
    drop(plumbing);
}
