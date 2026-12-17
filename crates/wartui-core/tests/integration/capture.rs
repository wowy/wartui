//! The whole chain, with a simulated fleet standing in for hardware.
//!
//! Every piece below is covered on its own elsewhere. This is the test that the
//! pieces are actually connected: that a frame arriving on the link becomes a
//! row in SQLite becomes a line in a file WiGLE would accept, without anyone
//! having to plug anything in.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rusqlite::OptionalExtension;
use tokio::sync::{oneshot, watch};
use wartui_bridge::LinkEvent;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::aid::{AidFiles, SavedAid, SavedPosition};
use wartui_core::engine::{Command, EngineConfig, FleetEngine, POSITION_ACC_M, StoreStats};
use wartui_core::export::{ExportFilter, wigle_csv};
use wartui_core::feed::{FixFeed, LocationFix, Pushed};
use wartui_core::gps::Gps;
use wartui_core::health::{Health, HealthReader};
use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, Tier};
use wartui_core::runtime::{drive, now};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, open_readonly};
use wartui_core::ubx::{Packet, mga_ini_pos_llh};
use wartui_proto::link::{BridgeToHost, HostToBridge};
use wartui_proto::plan::{PlanSettings, Planner};

#[tokio::test(start_paused = true)]
async fn drive_stores_sightings_that_export_when_fleet_simulated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");

    // Fast-forwarded, so the two seconds below cover whole sweeps.
    let link = SimTransport::new(SimConfig { node_count: 3, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator");

    let started = now();
    let info = CaptureInfo::default();
    let store = Store::create(&StoreConfig::new(&path), &info, started.unix_ms)
        .expect("creating the store");

    let config = EngineConfig {
        auto_start: true,
        position: PositionChain::new(
            vec![Tier::fixed(37.7749, -122.4194, Some(16.0))],
            DEFAULT_MAX_AGE,
        ),
        ..Default::default()
    };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, snapshot_rx) =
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
    tokio::time::sleep(Duration::from_secs(2)).await;
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    // The snapshot the UI would have been drawing.
    let snapshot = snapshot_rx.borrow().clone();
    assert_eq!(snapshot.nodes.len(), 3, "every simulated node should have been seen");
    assert!(snapshot.counters.observations > 0, "and should have reported something");
    assert_eq!(snapshot.counters.undecodable, 0, "the decoder agrees with the simulator");
    assert_eq!(snapshot.store.lost(), 0, "nothing should be lost at this rate");

    let conn = open_readonly(&path).expect("reopening the capture");
    let stored: i64 =
        conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).expect("counting");
    assert!(stored > 0, "observations should have reached the disk");

    let (ended, bridge): (Option<i64>, Option<Vec<u8>>) = conn
        .query_row("SELECT ended_at, bridge_mac FROM capture", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("capture row");
    assert!(ended.is_some(), "a stopped capture should close its capture row out");
    assert!(bridge.is_some(), "and should say which device it came through");

    // The P4's plan as its `Fleet` reports gave it: a share per slot, which a later heartbeat
    // from that slot reports holding, and that heartbeat names the node.
    let shares: Vec<(String, i64, u8)> = conn
        .prepare("SELECT slot, rx_at, epoch FROM assignment WHERE epoch != 0 ORDER BY id")
        .expect("shares")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("share rows")
        .collect::<Result<_, _>>()
        .expect("share values");
    let mut nodes = std::collections::HashSet::new();
    for (slot, rx_at, epoch) in &shares {
        let node: Option<Vec<u8>> = conn
            .query_row(
                "SELECT node_mac FROM heartbeat
                 WHERE slot = ?1 AND rx_at >= ?2 AND epoch = ?3 ORDER BY id LIMIT 1",
                rusqlite::params![slot, rx_at, epoch],
                |r| r.get(0),
            )
            .optional()
            .expect("adoption");
        let node = node.unwrap_or_else(|| panic!("a heartbeat from {slot} reports epoch {epoch}"));
        nodes.insert(node);
    }
    assert_eq!(nodes.len(), 3, "a share row per node: {shares:?}");
    // The clean stop withdraws every share.
    let last: Vec<u8> = conn
        .prepare(
            "SELECT epoch FROM assignment
             WHERE id IN (SELECT MAX(id) FROM assignment GROUP BY slot)",
        )
        .expect("last rows")
        .query_map([], |r| r.get(0))
        .expect("last row per slot")
        .collect::<Result<_, _>>()
        .expect("epochs");
    assert_eq!(last, vec![0, 0, 0], "each slot ends withdrawn");

    // The P4 boots stopped, the run starts it, and the clean quit stops it. The runtime records
    // changes, not every event or tick.
    let modes: Vec<String> = conn
        .prepare("SELECT v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
        .expect("settings history")
        .query_map([], |r| r.get::<_, String>(0))
        .expect("settings rows")
        .map(|v| {
            let v = v.expect("settings text");
            v.split(';').find_map(|kv| kv.strip_prefix("mode=")).expect("a mode").to_owned()
        })
        .collect();
    let mut changes = modes.clone();
    changes.dedup();
    assert_eq!(changes, ["none", "stopped", "wifi", "stopped"], "{modes:?}");

    let mut csv = Vec::new();
    let summary = wigle_csv(&conn, &ExportFilter::default(), &mut csv, "0.1.0").expect("exporting");
    let csv = String::from_utf8(csv).expect("the CSV is UTF-8");

    assert!(summary.rows > 0);
    assert_eq!(summary.unpositioned, 0, "a static position covers every row");
    assert_eq!(
        csv.lines().count() as u64,
        summary.rows + 2,
        "two header lines and one row per recapture window"
    );
    for row in csv.lines().skip(2) {
        let fields: Vec<&str> = row.split(',').collect();
        assert_eq!(fields.len(), 14, "WiGLE v1.6 has fourteen columns: {row}");
        assert!(matches!(fields[13], "WIFI" | "BLE"), "{row}");
        assert_eq!(fields[7], "37.7749", "{row}");
    }
    assert!(
        csv.contains("5A03BA0000 BAA2D00000 BAA2D02000"),
        "the simulated Passpoint networks carry their roaming consortium: {csv}"
    );
}

#[tokio::test(start_paused = true)]
async fn drive_records_settings_history_when_bluetooth_run_changes_pool_and_planner() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("settings.db");
    // The bridge starts on the even planner, so the change to weighted below is a change.
    let even = PlanSettings { planner: Planner::Even, ..PlanSettings::DEFAULT };
    let config = SimConfig { node_count: 2, speed: 60.0, planner: even, ..Default::default() };
    let link = SimTransport::new(config).start().expect("simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("store");
    // A Bluetooth run, so the bridge's pick of a node for it is a change too.
    let config =
        EngineConfig { auto_start: true, start_bluetooth: true, ..EngineConfig::default() };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, mut snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (command_tx, command_rx) = tokio::sync::mpsc::channel(4);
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
    // The bridge's first `Status`, so the change below is told apart from it, and both nodes,
    // so the bridge has two to give Bluetooth to one of.
    snapshot_rx
        .wait_for(|s| {
            s.pool.is_some()
                && s.ble_slot.is_some()
                && s.nodes.iter().filter(|n| n.adopted).count() == 2
        })
        .await
        .expect("the device reports a pool and gives one node the scan");
    command_tx
        .send(Command::SetPool { pool: wartui_proto::plan::ChannelPool::Us })
        .await
        .expect("pool command");
    command_tx
        .send(Command::SetPool { pool: wartui_proto::plan::ChannelPool::Us })
        .await
        .expect("same pool");
    // The bridge's answer, so the pool and the planner change in separate rows.
    snapshot_rx
        .wait_for(|s| s.pool == Some(wartui_proto::plan::ChannelPool::Us))
        .await
        .expect("the device takes the pool");
    let weighted = PlanSettings { planner: Planner::Weighted, ..PlanSettings::DEFAULT };
    command_tx.send(Command::SetPlanner(weighted)).await.expect("planner command");
    snapshot_rx
        .wait_for(|s| s.planner == Some(weighted))
        .await
        .expect("the device takes the planner");
    tokio::time::sleep(Duration::from_secs(1)).await;
    stop_tx.send(()).expect("stop");
    assert_eq!(capture.await.expect("capture").report.lost(), 0);
    let conn = open_readonly(&path).expect("read-only capture");
    let mut stmt = conn
        .prepare("SELECT v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
        .expect("history");
    let values = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("settings strings");
    // The scan mode changes in rows of its own as the run starts and stops the P4, so set it and
    // the time aside to read the pool, Bluetooth slot and planner history.
    let mut history: Vec<String> = values
        .iter()
        .map(|v| {
            v.split(';')
                .filter(|kv| !kv.starts_with("at_ms=") && !kv.starts_with("mode="))
                .collect::<Vec<_>>()
                .join(";")
        })
        .collect();
    history.dedup();
    assert_eq!(history.len(), 5, "initial settings and four changes, not the repeated request");
    assert!(history[0].contains("pool=none;"), "before the device's first `Status`");
    assert!(history[0].ends_with(";planner=none;sparse_nodes=none"), "{}", history[0]);
    assert!(history[1].ends_with(";planner=even;sparse_nodes=auto"), "{}", history[1]);
    assert!(history[1].contains("pool=all;") && history[1].contains("ble_slot=none;"));
    assert!(values.iter().any(|v| v.contains(";mode=wifi+bluetooth;")), "{values:?}");
    assert!(values.last().expect("a row").contains(";mode=stopped;"), "a clean quit stops");
    // The highest slot, which the bridge's planner picks.
    let node = wartui_proto::mac::full(&SimTransport::node_mac(1)).to_string();
    assert!(
        history[2].contains("pool=all;")
            && history[2].contains("ble_slot=A2;")
            && history[2].contains(&format!(";ble_node={node};planner=even;")),
        "{}",
        history[2]
    );
    assert!(history[3].contains("pool=us;") && history[3].contains("ble_slot=A2;"));
    assert!(history[4].ends_with(";planner=weighted;sparse_nodes=auto"), "{}", history[4]);
}

/// Two fixes a few streets apart, so a row can be told which one it was written
/// under. Both are somewhere in Munich; the static fallback below is in San
/// Francisco, which makes the tier that answered obvious from the coordinates.
const FIRST: &[u8] = b"$GPGGA,123519.00,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*69";
const SECOND: &[u8] = b"$GPGGA,123529.00,4810.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*6C";

#[tokio::test(start_paused = true)]
async fn drive_attaches_gps_positions_when_receiver_moves() {
    // The point of the GPS tier: not one position for the run, but the position
    // at the moment each observation arrived.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("drive.db");

    let link = SimTransport::new(SimConfig { node_count: 2, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator");

    let started = now();
    let info = CaptureInfo::default();
    let store = Store::create(&StoreConfig::new(&path), &info, started.unix_ms)
        .expect("creating the store");

    let gps = Gps::detached();
    gps.feed(FIRST, started.unix_ms);
    // One node scans Bluetooth, which is what keeps observations arriving for the
    // whole drive: advertisers rotate their addresses and never fall into the dedup
    // ring, while the access points are all reported in the first sweep. Without a
    // live stream there is nothing for the second fix to be attached to.
    let config = EngineConfig {
        auto_start: true,
        start_bluetooth: true,
        // A static position underneath, to prove the receiver is what the rows
        // actually used rather than the only thing they could have used.
        position: PositionChain::new(
            vec![Tier::receiver(gps.clone()), Tier::fixed(37.7749, -122.4194, Some(16.0))],
            Duration::from_secs(60),
        ),
        ..Default::default()
    };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, _snapshot_rx) =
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
    tokio::time::sleep(Duration::from_millis(700)).await;
    gps.feed(SECOND, now().unix_ms);
    tokio::time::sleep(Duration::from_millis(700)).await;
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    let conn = open_readonly(&path).expect("reopening the capture");
    let sources: Vec<String> = conn
        .prepare("SELECT DISTINCT pos_source FROM observation")
        .and_then(|mut q| q.query_map([], |r| r.get(0)).and_then(Iterator::collect))
        .expect("reading back the sources");
    assert_eq!(sources, vec!["gps".to_owned()], "the receiver outranks the typed-in position");

    let latitudes: Vec<f64> = conn
        .prepare("SELECT DISTINCT lat FROM observation ORDER BY lat")
        .and_then(|mut q| q.query_map([], |r| r.get(0)).and_then(Iterator::collect))
        .expect("reading back the latitudes");
    assert_eq!(
        latitudes.len(),
        2,
        "rows follow the receiver rather than freezing at the first fix"
    );

    let mut csv = Vec::new();
    let summary = wigle_csv(&conn, &ExportFilter::default(), &mut csv, "0.1.0").expect("exporting");
    let csv = String::from_utf8(csv).expect("the CSV is UTF-8");
    assert!(summary.rows > 0);
    for row in csv.lines().skip(2) {
        let fields: Vec<&str> = row.split(',').collect();
        assert!(fields[7].starts_with("48.1"), "the receiver\'s latitude, not the fallback: {row}");
        // The receiver's own dilution of precision, carried all the way to the
        // column WiGLE reads it from — 0 there means "unknown".
        assert_eq!(fields[10], "4.5", "{row}");
    }
    assert!(
        csv.contains(",76,BLE"),
        "the simulated advertisers carry their manufacturer identifiers: {csv}"
    );
    assert!(
        csv.lines().any(|row| row.ends_with(",BLE") && row.split(',').nth(1) != Some("")),
        "and some their names, in the SSID column: {csv}"
    );
}

#[tokio::test(start_paused = true)]
async fn drive_stores_platform_positions_when_chain_has_a_feed() {
    // A phone's location services, as a platform adapter pushes them.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("platform.db");
    let link = SimTransport::new(SimConfig { node_count: 2, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");

    let feed = FixFeed::new(Duration::from_secs(60));
    // Taken before it arrived, as a platform's fixes are.
    let taken_ms = started.unix_ms - 1_500;
    let fix = LocationFix {
        lat: 37.7749,
        lon: -122.4194,
        alt_msl: Some(16.0),
        accuracy_m: Some(8.0),
        at_ms: taken_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix, started.unix_ms), Pushed::Taken);
    let config = EngineConfig {
        auto_start: true,
        position: PositionChain::new(vec![Tier::fixes(feed)], Duration::from_secs(60)),
        ..Default::default()
    };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, _snapshot_rx) =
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
    tokio::time::sleep(Duration::from_secs(2)).await;
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    let conn = open_readonly(&path).expect("reopening the capture");
    let positions: Vec<(String, Option<i64>)> = conn
        .prepare("SELECT DISTINCT pos_source, pos_at FROM observation")
        .and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).and_then(Iterator::collect)
        })
        .expect("reading back the positions");
    assert_eq!(positions, vec![("platform".to_owned(), Some(taken_ms))], "the fix's own time");
}

/// Two satellites in view.
const GSV: &[u8] = b"$GPGSV,1,1,02,10,63,137,17,08,49,090,26,1*69";

#[tokio::test(start_paused = true)]
async fn drive_keeps_no_bridge_satellites_when_sky_command_turns_them_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("sky.db");
    let link = SimTransport::new(SimConfig { node_count: 1, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");

    let gps = Gps::bridged(Duration::from_secs(5));
    gps.feed(FIRST, started.unix_ms);
    let config = EngineConfig {
        position: PositionChain::new(vec![Tier::receiver(gps.clone())], DEFAULT_MAX_AGE),
        ..Default::default()
    };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, _snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (command_tx, command_rx) = tokio::sync::mpsc::channel(4);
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

    // As the GPS modal leaves it: the sky lists on, and a list in view.
    command_tx.send(Command::SetGpsSky(true)).await.expect("the engine is listening");
    tokio::time::sleep(Duration::from_millis(100)).await;
    gps.feed(GSV, now().unix_ms);
    assert_eq!(gps.view().sky.satellites.len(), 2);

    command_tx.send(Command::SetGpsSky(false)).await.expect("the engine is listening");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sky = gps.view().sky;
    assert!(sky.satellites.is_empty(), "{sky:?}");
    assert!(sky.lat.is_some(), "the GGA fields stay");
    // One already in flight when the receiver was told to stop.
    gps.feed(GSV, now().unix_ms);
    let sky = gps.view().sky;
    assert!(sky.satellites.is_empty(), "{sky:?}");

    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
}

#[tokio::test(start_paused = true)]
async fn drive_notes_engine_rate_on_bridge_receiver_when_rate_changes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("rate.db");
    let link = SimTransport::new(SimConfig { node_count: 1, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");

    let gps = Gps::bridged(Duration::from_secs(5));
    let config = EngineConfig {
        position: PositionChain::new(vec![Tier::receiver(gps.clone())], DEFAULT_MAX_AGE),
        gps_rate_hz: 3,
        ..Default::default()
    };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, _snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (command_tx, command_rx) = tokio::sync::mpsc::channel(4);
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

    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(gps.view().written_rate_hz, Some(3));
    command_tx.send(Command::SetGpsRate(1)).await.expect("the engine is listening");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(gps.view().written_rate_hz, Some(1));

    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
}

#[tokio::test(start_paused = true)]
async fn drive_builds_bridge_satellites_when_run_waits_for_fix() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("sky.db");
    let link = SimTransport::new(SimConfig { node_count: 1, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");

    let gps = Gps::bridged(Duration::from_secs(5));
    let config = EngineConfig {
        auto_start: true,
        wait_for_fix: true,
        position: PositionChain::new(vec![Tier::receiver(gps.clone())], DEFAULT_MAX_AGE),
        ..Default::default()
    };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, _snapshot_rx) =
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

    // No GPS modal: the wait alone turns the lists on.
    tokio::time::sleep(Duration::from_millis(100)).await;
    gps.feed(GSV, now().unix_ms);
    assert_eq!(gps.view().sky.satellites.len(), 2);

    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
    let sky = gps.view().sky;
    assert!(sky.satellites.is_empty(), "the quit's stop ends the wait: {sky:?}");
}

#[tokio::test(start_paused = true)]
async fn drive_ends_on_host_row_with_final_counts_when_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");

    let link = SimTransport::new(SimConfig { node_count: 2, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");
    let engine = FleetEngine::new(EngineConfig::default(), started);
    let (snapshot_tx, snapshot_rx) =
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
    // One sample at the start, two more on the timer, then the one at shutdown.
    tokio::time::sleep(Duration::from_secs(12)).await;
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    let counters = snapshot_rx.borrow().counters;
    let conn = open_readonly(&path).expect("reopening the capture");
    let rows: i64 =
        conn.query_row("SELECT COUNT(*) FROM host_status", [], |r| r.get(0)).expect("counting");
    assert_eq!(rows, 4, "one at the start, one every 5 s and one at shutdown");
    let last: (i64, i64, i64) = conn
        .query_row(
            "SELECT frames, duplicate_batches, incompatible
             FROM host_status ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("the last host row");
    let expected = (counters.frames, counters.duplicate_batches, counters.incompatible);
    assert_eq!(last, (expected.0 as i64, expected.1 as i64, expected.2 as i64));
    assert!(counters.frames > 0, "the fleet was heard");

    let host_frames: i64 = conn
        .query_row("SELECT MAX(host_frames) FROM bridge_status", [], |r| r.get(0))
        .expect("a device status row");
    assert!(host_frames > 0, "status replies carry the frames read so far");
}

/// The host's health as each `host_status` row of a short simulated capture recorded it, read
/// through `health`.
async fn host_health_rows(health: Option<HealthReader>) -> Vec<[Option<i64>; 5]> {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");

    let link = SimTransport::new(SimConfig { node_count: 1, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");
    let engine = FleetEngine::new(EngineConfig::default(), started);
    let (snapshot_tx, _snapshot_rx) =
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
            health,
            None,
            Vec::new(),
        )
        .await
    });
    tokio::time::sleep(Duration::from_secs(7)).await;
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    let conn = open_readonly(&path).expect("reopening the capture");
    let mut rows = conn
        .prepare(
            "SELECT throttled, soc_temp_mc, battery_mv, battery_ma, battery_pct
             FROM host_status ORDER BY id",
        )
        .expect("preparing");
    rows.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?]))
        .expect("reading host rows")
        .collect::<Result<_, _>>()
        .expect("each host row")
}

#[tokio::test(start_paused = true)]
async fn drive_records_injected_health_when_a_reader_is_given() {
    let read = Health {
        throttled: Some(0x5_0005),
        soc_temp_mc: Some(61_234),
        battery_mv: Some(4_185),
        battery_ma: Some(-21),
        battery_pct: Some(76),
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let reader: HealthReader = Box::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
        read
    });
    let rows = host_health_rows(Some(reader)).await;
    assert!(rows.len() >= 2, "a row at the start and one at shutdown: {rows:?}");
    assert_eq!(calls.load(Ordering::Relaxed), rows.len(), "read once per host sample");
    for row in rows {
        assert_eq!(row, [Some(0x5_0005), Some(61_234), Some(4_185), Some(-21), Some(76)]);
    }
}

#[tokio::test(start_paused = true)]
async fn drive_records_no_health_when_no_reader_is_given() {
    let rows = host_health_rows(None).await;
    assert!(rows.len() >= 2, "a row at the start and one at shutdown: {rows:?}");
    for row in rows {
        assert_eq!(row, [None; 5]);
    }
}

#[tokio::test(start_paused = true)]
async fn drive_leaves_link_open_when_it_stops() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let link = SimTransport::new(SimConfig { node_count: 2, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");
    let engine = FleetEngine::new(EngineConfig { auto_start: true, ..Default::default() }, started);
    let (snapshot_tx, _snapshot_rx) =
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
        .await;
        link
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    stop_tx.send(()).expect("the capture is still running");
    let mut link = capture.await.expect("the capture task should not panic");

    // The handle the capture borrowed still reaches the bridge.
    link.send_bulk(HostToBridge::GetStatus).expect("the link takes a command");
    let answered = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(event) = link.recv().await {
            if matches!(event, LinkEvent::Message(BridgeToHost::Status { .. })) {
                return true;
            }
        }
        false
    })
    .await
    .expect("an answer within five seconds");
    assert!(answered, "the simulator answered GetStatus");
}

#[tokio::test(start_paused = true)]
async fn drive_connects_engine_when_bridge_was_announced_already() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let mut link = SimTransport::new(SimConfig { node_count: 2, ..Default::default() })
        .start()
        .expect("starting the simulator");
    // The caller takes the announcement, as a front end's wait for `Ready` does.
    let announced = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(LinkEvent::Connected(info)) = link.recv().await {
                return info;
            }
        }
    })
    .await
    .expect("the simulator announces itself");
    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");
    let engine = FleetEngine::new(EngineConfig::default(), started);
    let (snapshot_tx, mut snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = tokio::sync::mpsc::channel(4);
    let mac = announced.mac;
    let capture = tokio::spawn(async move {
        let mut link = link;
        drive(
            &mut link,
            Some(announced),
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

    let up = tokio::time::timeout(
        Duration::from_secs(5),
        snapshot_rx.wait_for(|snapshot| snapshot.link_up),
    )
    .await
    .expect("the engine comes up without a second announcement")
    .expect("the capture is running")
    .clone();
    assert_eq!(up.bridge.as_ref().map(|bridge| bridge.mac), Some(mac));
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
}

#[tokio::test(start_paused = true)]
async fn drive_loads_bridge_file_and_saves_fresh_position_when_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("aid.db");
    let mut link = SimTransport::new(SimConfig { node_count: 1, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let announced = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(LinkEvent::Connected(info)) = link.recv().await {
                return info;
            }
        }
    })
    .await
    .expect("the simulator announces itself");
    let mac = announced.mac;
    // What an earlier run saved for this bridge, an hour old and with no position.
    let files = AidFiles::new(dir.path().join("gps-aid"));
    let database = Packet { class: 0x13, id: 0x80, payload: &[1, 2, 3] }.frame();
    let earlier =
        SavedAid { dumped_ms: now().unix_ms - 3_600_000, position: None, database: vec![database] };
    files.save(&mac, &earlier).expect("saved");

    let started = now();
    let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), started.unix_ms)
        .expect("creating the store");
    let gps = Gps::bridged(Duration::from_secs(5));
    let config = EngineConfig {
        auto_start: true,
        position: PositionChain::new(vec![Tier::receiver(gps.clone())], DEFAULT_MAX_AGE),
        gps_aid: Some(files.clone()),
        ..Default::default()
    };
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, _snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = tokio::sync::mpsc::channel(4);
    let capture = tokio::spawn(async move {
        let mut link = link;
        drive(
            &mut link,
            Some(announced),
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

    tokio::time::sleep(Duration::from_millis(100)).await;
    gps.feed(FIRST, now().unix_ms);
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");

    // The quit waits for the save, so the file holds it once the capture has ended.
    let (fix, fix_ms) = gps.latest().expect("a fix");
    let frame = mga_ini_pos_llh(
        fix.lat.expect("a latitude"),
        fix.lon.expect("a longitude"),
        fix.alt.expect("an altitude"),
        POSITION_ACC_M,
    );
    let refreshed = SavedAid { position: Some(SavedPosition { frame, fix_ms }), ..earlier };
    assert_eq!(files.load(&mac), Some(refreshed));
}
