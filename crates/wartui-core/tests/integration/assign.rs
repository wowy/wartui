//! The Phase 4 milestone, run against a simulated fleet.
//!
//! A node's heartbeat carries the epoch of the assignment it holds, so
//! adoption — not just the bus's delivery — is directly observable rather than
//! inferred from a sweep period. Nothing but the bridge's planner decides what a
//! node holds, and the host mirrors its plan. The only thing that moves a share
//! here is how many nodes there are to share with.
//!
//! This is the same check to make against real hardware: bring a second node
//! up and watch the first one's assignment narrow and get re-adopted under a
//! fresh epoch. The simulator makes it a test rather than an evening.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::engine::{EngineConfig, FleetEngine, Snapshot, StoreStats};
use wartui_core::runtime::{drive, now};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, open_readonly};
use wartui_proto::plan::{ChannelPool, ChannelSet};

/// How much faster than real time the fake fleet runs.
const SPEED: u32 = 60;

/// Wait for something to become true of the published snapshot, or give up.
///
/// Polls rather than waits on `changed()` so a condition that is already true
/// does not hang, and so a failure reports the state it gave up on.
async fn until(
    rx: &watch::Receiver<Arc<Snapshot>>,
    what: &str,
    mut ready: impl FnMut(&Snapshot) -> bool,
) -> Arc<Snapshot> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let snapshot = rx.borrow().clone();
        if ready(&snapshot) {
            return snapshot;
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Run a fleet of `nodes` until every one of them has *adopted* its share —
/// its own heartbeat reports the epoch it was dealt, not merely took delivery
/// of it — and report each node's adopted channels, in fleet order.
///
/// Nobody asks for any of it but the run's own start: the nodes turn up, the
/// bridge's planner cuts the pool, and each takes its share.
async fn settle(path: &Path, nodes: u8) -> Vec<ChannelSet> {
    let link = SimTransport::new(SimConfig {
        node_count: nodes,
        speed: f64::from(SPEED),
        ..Default::default()
    })
    .start()
    .expect("starting the simulator");

    let started = now();
    let info = CaptureInfo::default();
    let store =
        Store::create(&StoreConfig::new(path), &info, started.unix_ms).expect("creating the store");
    let config = EngineConfig { auto_start: true, ..EngineConfig::default() };
    let engine = FleetEngine::new(config, started);

    let (snapshot_tx, snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = mpsc::channel(4);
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

    // Every node, because the last one to arrive re-cuts every share: a check
    // made before that would be against a range some node no longer holds.
    let settled = until(&snapshot_rx, "every node to adopt its share", |s| {
        s.nodes.len() == usize::from(nodes) && s.nodes.iter().all(|n| n.adopted)
    })
    .await;

    let channels: Vec<ChannelSet> =
        settled.nodes.iter().map(|n| n.share.expect("adopted has one").channels).collect();
    assert!(settled.nodes.iter().all(|n| !n.share.is_some_and(|s| s.ble)), "nobody asked");
    let slot = settled.nodes[0].state.slot.to_string();

    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    // The heartbeat that confirmed the first node held its share.
    let conn = open_readonly(path).expect("reopening the capture");
    let epoch: i64 = conn
        .query_row(
            "SELECT epoch FROM heartbeat WHERE slot = ?1 AND epoch != 0 ORDER BY id DESC",
            [&slot],
            |row| row.get(0),
        )
        .expect("a heartbeat row");
    assert_eq!(
        Some(u8::try_from(epoch).expect("an epoch")),
        settled.nodes[0].share.map(|s| s.epoch),
        "the stored heartbeat says the node held its share"
    );

    channels
}

#[tokio::test(start_paused = true)]
async fn drive_sends_new_epoch_when_second_node_narrows_share() {
    let dir = tempfile::tempdir().expect("temp dir");

    let alone = settle(&dir.path().join("lone.db"), 1).await;
    assert_eq!(alone[0], ChannelPool::All.channels(), "a fleet of one shares with nobody");

    let paired = settle(&dir.path().join("fleet.db"), 2).await;
    assert!(paired[0].len() < alone[0].len(), "narrower now it shares the pool");
    assert!(paired[1].len() < alone[0].len());

    let covered: BTreeSet<u8> = paired[0].indices().chain(paired[1].indices()).collect();
    assert_eq!(covered.len() as u32, paired[0].len() + paired[1].len(), "disjoint shares");
    assert_eq!(covered.len() as u32, alone[0].len(), "and together the whole pool");
}

/// Run the fleet of `config` until the node at index `out` has heartbeated twice and every other
/// node has adopted its share, and return that view, in which `out` holds none.
async fn settle_without(config: SimConfig, out: u8) -> Arc<Snapshot> {
    let dir = tempfile::tempdir().expect("temp dir");
    let nodes = usize::from(config.node_count);
    let link = SimTransport::new(config).start().expect("starting the simulator");

    let started = now();
    let info = CaptureInfo::default();
    let store =
        Store::create(&StoreConfig::new(dir.path().join("fleet.db")), &info, started.unix_ms)
            .expect("creating the store");
    let config = EngineConfig { auto_start: true, ..EngineConfig::default() };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = mpsc::channel(4);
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

    let out = SimTransport::node_mac(out);
    let settled = until(&snapshot_rx, "the rest to adopt and the one left out to show", |s| {
        s.nodes.len() == nodes
            && s.nodes
                .iter()
                .all(|n| if n.state.mac == Some(out) { n.state.heartbeats >= 2 } else { n.adopted })
    })
    .await;
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    let node = settled.nodes.iter().find(|n| n.state.mac == Some(out)).expect("visible");
    assert!(!node.assignable);
    assert!(node.share.is_none(), "never dealt a share");
    settled
}

/// The channels the fleet holds, each once.
fn held(snapshot: &Snapshot) -> ChannelSet {
    let mut held = ChannelSet::empty();
    for share in snapshot.nodes.iter().filter_map(|n| n.share) {
        for idx in share.channels.indices() {
            assert!(!held.contains(idx), "channel index {idx} dealt twice");
            held.insert(idx);
        }
    }
    held
}

#[tokio::test(start_paused = true)]
async fn drive_leaves_node_out_of_plan_when_it_needs_update() {
    let config = SimConfig {
        node_count: 2,
        speed: f64::from(SPEED),
        outdated_node: Some(1),
        ..Default::default()
    };
    let settled = settle_without(config, 1).await;
    assert_eq!(held(&settled), ChannelPool::All.channels(), "the current node has the whole pool");
    assert_eq!(settled.counters.incompatible, 0, "a named node, not an older record");
}

#[tokio::test(start_paused = true)]
async fn drive_deals_every_channel_to_the_rest_when_one_node_has_its_radio_off() {
    let config = SimConfig {
        node_count: 3,
        speed: f64::from(SPEED),
        radio_off_node: Some(1),
        ..Default::default()
    };
    let settled = settle_without(config, 1).await;
    assert_eq!(held(&settled), ChannelPool::All.channels(), "the other two hold the whole pool");
    let off = settled.nodes.iter().find(|n| !n.assignable).expect("the one with its radio off");
    assert!(off.alive, "it heartbeats on");
    assert!(off.state.capabilities.is_some_and(|caps| caps.radio_off));
}
