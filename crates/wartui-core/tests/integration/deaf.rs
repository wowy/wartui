//! A node deaf on a channel, end to end: the simulated fleet makes one, the engine judges it from
//! the node's `Listen` records and asks it once to calibrate its receiver again, and the capture
//! records both.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{oneshot, watch};
use wartui_bridge::sim::{
    CALIBRATION_MS, DEAF_FLOOR, HEARD_FLOOR, SimConfig, SimDeaf, SimTransport,
};
use wartui_core::engine::{
    DeafTry, EngineConfig, FleetEngine, NodeState, Snapshot, StoreStats, Verdict,
};
use wartui_core::feed::{FixFeed, LocationFix};
use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, Tier};
use wartui_core::runtime::{drive, now};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, open_readonly};

/// The channel the simulated node is deaf on.
const DEAF_ON: u8 = 48;

/// How long, on the paused clock, a test waits for the engine to reach what it is after.
const PATIENCE: Duration = Duration::from_secs(600);

/// A node deaf on [`DEAF_ON`] from the start, which the run's first calibration cures.
const DEAF: SimDeaf =
    SimDeaf { node: 0, channel: DEAF_ON, after_dwells: 0, stays_through: 0, near_total: false };

/// A `deaf_pair` row on [`DEAF_ON`].
#[derive(Debug)]
struct PairRow {
    action: String,
    tier: String,
    dwells: i64,
    frames: i64,
    weakest: Option<i8>,
    /// The weakest frame on the channel in the `listen` rows before it.
    weakest_before: Option<i8>,
}

/// A `calibration` row: its outcome and how long it took.
type CalibrationRow = (String, Option<u16>);

/// Drive north from 0, 0, a place nobody drives, at 20 m a second of the paused clock, giving
/// `feed` a fix each second until the task is aborted. A verdict needs the device to move. The fix
/// is dated by the real clock, which is what [`now`] reads the wall time from.
async fn drive_north(feed: FixFeed) {
    let mut each_second = tokio::time::interval(Duration::from_secs(1));
    let mut north_m = 0.0;
    loop {
        each_second.tick().await;
        north_m += 20.0;
        let at_ms = now().unix_ms;
        let fix = LocationFix {
            lat: north_m / 111_195.0,
            lon: 0.0,
            alt_msl: None,
            accuracy_m: Some(5.0),
            at_ms,
            mock: false,
        };
        // Refused only if the real clock steps back, and the next one is taken.
        let _ = feed.push(fix, at_ms);
    }
}

/// What a capture over a one-node simulated fleet on a moving device, its node `deaf`, shows once
/// `done` holds of the node: the node's state, and the capture's `deaf_pair` and `calibration`
/// rows.
async fn deaf_capture(
    deaf: SimDeaf,
    done: impl Fn(&NodeState) -> bool,
) -> (NodeState, Vec<PairRow>, Vec<CalibrationRow>) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    // One node holds every channel, so it dwells on the deaf one. Fast-forwarded, so thousands of
    // sweeps go by on the paused clock, but no faster: every dwell before the device counts as
    // moving is simulated for nothing.
    let link = SimTransport::new(SimConfig {
        node_count: 1,
        speed: 200.0,
        wifi_networks: 20,
        deaf: Some(deaf),
        ..Default::default()
    })
    .start()
    .expect("starting the simulator");

    let started = now();
    let info = CaptureInfo { recover_deaf: true, ..CaptureInfo::default() };
    let store = Store::create(&StoreConfig::new(&path), &info, started.unix_ms)
        .expect("creating the store");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let position = PositionChain::new(vec![Tier::fixes(feed.clone())], DEFAULT_MAX_AGE);
    let moving = tokio::spawn(drive_north(feed));
    let config =
        EngineConfig { auto_start: true, recover_deaf: true, position, ..Default::default() };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, mut snapshots) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = tokio::sync::mpsc::channel(4);
    let capture = tokio::spawn(async move {
        let mut link = link;
        drive(
            &mut link,
            None,
            store,
            engine,
            snapshot_tx,
            command_rx,
            stop_rx,
            None,
            None,
            Vec::new(),
        )
        .await
    });

    let node = |snapshot: &Snapshot| snapshot.nodes.first().map(|view| view.state.clone());
    let reached = tokio::time::timeout(
        PATIENCE,
        snapshots.wait_for(|snapshot| node(snapshot).is_some_and(|state| done(&state))),
    )
    .await
    .is_ok();
    let state = node(&snapshots.borrow()).expect("the node");
    assert!(reached, "the node never got there: {state:?}");
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
    moving.abort();

    let conn = open_readonly(&path).expect("reopening the capture");
    let pairs = conn
        .prepare(
            "SELECT action, tier, dwells, frames, weakest_rssi,
                    (SELECT MIN(weakest_rssi) FROM listen
                     WHERE listen.channel = deaf_pair.channel AND listen.rx_at < deaf_pair.rx_at)
             FROM deaf_pair WHERE channel = ?1 ORDER BY id",
        )
        .expect("deaf pairs")
        .query_map([DEAF_ON], |r| {
            Ok(PairRow {
                action: r.get(0)?,
                tier: r.get(1)?,
                dwells: r.get(2)?,
                frames: r.get(3)?,
                weakest: r.get(4)?,
                weakest_before: r.get(5)?,
            })
        })
        .expect("deaf pair rows")
        .collect::<Result<_, _>>()
        .expect("pairs");
    let cycles: i64 = conn
        .query_row("SELECT COUNT(*) FROM power_cycle", [], |r| r.get(0))
        .expect("counting power cycles");
    assert_eq!(cycles, 0, "only the operator power-cycles a node");
    let calibrations = conn
        .prepare("SELECT outcome, took_ms FROM calibration ORDER BY id")
        .expect("calibrations")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("calibration rows")
        .collect::<Result<_, _>>()
        .expect("outcomes");
    (state, pairs, calibrations)
}

/// The action and tier of each of `pairs`.
fn actions_and_tiers(pairs: &[PairRow]) -> Vec<(&str, &str)> {
    pairs.iter().map(|pair| (pair.action.as_str(), pair.tier.as_str())).collect()
}

/// The verdict on `node`'s pair on [`DEAF_ON`] in its current life.
fn verdict_on(node: &NodeState) -> Option<Verdict> {
    node.deaf.pair(DEAF_ON).and_then(|pair| pair.verdict)
}

/// The rows a node calibrated once by the run leaves: its answer to the bridge after its boot, and
/// its answer to the run.
fn calibrated() -> [CalibrationRow; 2] {
    [(); 2].map(|()| ("calibrated".to_owned(), Some(CALIBRATION_MS)))
}

#[tokio::test(start_paused = true)]
async fn drive_cures_deaf_node_with_one_calibration_when_it_clears_the_channel() {
    let (node, pairs, calibrations) = deaf_capture(DEAF, |node| {
        node.deaf_try == DeafTry::Done && verdict_on(node) == Some(Verdict::Healthy)
    })
    .await;

    assert_eq!(node.reboots, 0, "a calibration restarts nothing");
    assert!(node.deaf_channels().is_empty());
    assert_eq!(node.deaf_tried_on, [DEAF_ON]);
    assert_eq!(actions_and_tiers(&pairs), [("calibrate", "frames")]);
    assert_eq!(calibrations, calibrated());
}

#[tokio::test(start_paused = true)]
async fn drive_asks_deaf_node_to_calibrate_once_when_it_stays_deaf() {
    let (node, pairs, calibrations) =
        deaf_capture(SimDeaf { stays_through: u32::MAX, ..DEAF }, |node| {
            node.deaf_try == DeafTry::Done && verdict_on(node) == Some(Verdict::Deaf)
        })
        .await;

    assert_eq!(node.reboots, 0);
    assert_eq!(node.deaf_channels(), [DEAF_ON]);
    assert_eq!(actions_and_tiers(&pairs), [("calibrate", "frames"), ("none", "frames")]);
    assert_eq!(calibrations, calibrated(), "one request, and no second");
}

#[tokio::test(start_paused = true)]
async fn drive_asks_near_total_deaf_node_to_calibrate_when_it_hears_few_frames() {
    // One frame in a hundred dwells never reaches the first tier's 50 frames by 2,000 dwells, so
    // only the quiet tier can judge it, and its request is the run's one, as the first tier's is.
    let (node, pairs, calibrations) = deaf_capture(SimDeaf { near_total: true, ..DEAF }, |node| {
        node.deaf_try == DeafTry::Done && verdict_on(node) == Some(Verdict::Healthy)
    })
    .await;

    assert_eq!(node.reboots, 0);
    assert!(node.deaf_channels().is_empty());
    assert_eq!(node.deaf_tried_on, [DEAF_ON]);
    assert_eq!(actions_and_tiers(&pairs), [("calibrate", "few_frames")]);
    assert!(pairs.iter().all(|pair| pair.frames < 50), "{pairs:?}");
    assert_eq!(calibrations, calibrated());
}

#[tokio::test(start_paused = true)]
async fn drive_cures_node_with_one_calibration_when_it_goes_deaf_mid_run() {
    // The weak frames it hears first make its first window healthy, whether the device counts as
    // moving yet or not, so two deaf windows settle it.
    let deaf = SimDeaf { after_dwells: 1_000, ..DEAF };
    let (node, pairs, calibrations) = deaf_capture(deaf, |node| {
        node.deaf_try == DeafTry::Done && verdict_on(node) == Some(Verdict::Healthy)
    })
    .await;

    assert_eq!(node.reboots, 0, "a calibration restarts nothing");
    assert!(node.deaf_channels().is_empty());
    assert_eq!(node.deaf_tried_on, [DEAF_ON]);
    assert_eq!(actions_and_tiers(&pairs), [("calibrate", "frames")]);
    let pair = &pairs[0];
    assert_eq!(pair.weakest_before, Some(HEARD_FLOOR), "it heard well before: {pair:?}");
    assert_eq!(pair.weakest, Some(DEAF_FLOOR), "the settling window's alone: {pair:?}");
    assert!(pair.dwells < 2_000, "one window of three: {pair:?}");
    assert_eq!(calibrations, calibrated());
}
