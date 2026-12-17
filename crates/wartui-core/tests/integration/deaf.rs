//! A node deaf on a channel, end to end: the simulated fleet makes one, the engine judges it from
//! the node's `Listen` records and power-cycles it once, and the capture records both.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{oneshot, watch};
use wartui_bridge::sim::{SimConfig, SimDeaf, SimTransport};
use wartui_core::engine::{
    DeafCycle, EngineConfig, FleetEngine, NodeState, Snapshot, StoreStats, Verdict,
};
use wartui_core::runtime::{drive, now};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, open_readonly};

/// The channel the simulated node is deaf on.
const DEAF_ON: u8 = 48;

/// How long, on the paused clock, a test waits for the engine to reach what it is after.
const PATIENCE: Duration = Duration::from_secs(600);

/// What a capture over a one-node simulated fleet, its node deaf on [`DEAF_ON`] for `boots`
/// boots, shows once `done` holds of the node: the node's state, and the capture's `deaf_pair`
/// actions and `power_cycle` outcomes and reasons.
async fn deaf_capture(
    boots: u32,
    done: impl Fn(&NodeState) -> bool,
) -> (NodeState, Vec<String>, Vec<(String, String)>) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    // One node holds every channel, so it dwells on the deaf one. Fast-forwarded, so a thousand
    // sweeps go by on the paused clock.
    let link = SimTransport::new(SimConfig {
        node_count: 1,
        speed: 1_000.0,
        wifi_networks: 20,
        deaf: Some(SimDeaf { node: 0, channel: DEAF_ON, boots }),
        ..Default::default()
    })
    .start()
    .expect("starting the simulator");

    let started = now();
    let info = CaptureInfo { recover_deaf: true, ..CaptureInfo::default() };
    let store = Store::create(&StoreConfig::new(&path), &info, started.unix_ms)
        .expect("creating the store");
    let config = EngineConfig { auto_start: true, recover_deaf: true, ..Default::default() };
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

    let conn = open_readonly(&path).expect("reopening the capture");
    let actions = conn
        .prepare("SELECT action FROM deaf_pair WHERE channel = ?1 ORDER BY id")
        .expect("deaf pairs")
        .query_map([DEAF_ON], |r| r.get(0))
        .expect("deaf pair rows")
        .collect::<Result<_, _>>()
        .expect("actions");
    let cycles = conn
        .prepare("SELECT outcome, reason FROM power_cycle ORDER BY id")
        .expect("power cycles")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("power cycle rows")
        .collect::<Result<_, _>>()
        .expect("outcomes");
    (state, actions, cycles)
}

/// The verdict on `node`'s pair on [`DEAF_ON`] in its current life.
fn verdict_on(node: &NodeState) -> Option<Verdict> {
    node.deaf.pair(DEAF_ON).and_then(|pair| pair.verdict)
}

#[tokio::test(start_paused = true)]
async fn drive_cures_deaf_node_with_one_power_cycle_when_restart_clears_it() {
    let (node, actions, cycles) = deaf_capture(1, |node| {
        node.deaf_cycle == DeafCycle::Done && verdict_on(node) == Some(Verdict::Healthy)
    })
    .await;

    assert_eq!(node.reboots, 1, "the cycle's restart");
    assert!(node.deaf_channels().is_empty());
    assert_eq!(node.deaf_cycled_on, [DEAF_ON]);
    assert_eq!(actions, ["power_cycle"]);
    assert_eq!(cycles, [("done".to_owned(), "deaf".to_owned())]);
}

#[tokio::test(start_paused = true)]
async fn drive_power_cycles_deaf_node_once_when_it_stays_deaf() {
    let (node, actions, cycles) = deaf_capture(u32::MAX, |node| {
        node.deaf_cycle == DeafCycle::Done && verdict_on(node) == Some(Verdict::Deaf)
    })
    .await;

    assert_eq!(node.reboots, 1, "one cycle, and no second");
    assert_eq!(node.deaf_channels(), [DEAF_ON]);
    assert_eq!(actions, ["power_cycle", "none"]);
    assert_eq!(cycles, [("done".to_owned(), "deaf".to_owned())]);
}
