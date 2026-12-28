//! The store and the export, end to end through a real SQLite file.
//!
//! The export's job is to fold a network's many sightings into recapture
//! windows and pick one row per window, and to format it the way WiGLE will
//! accept. Both halves are easy to get subtly wrong and impossible to notice
//! from the outside — a file WiGLE rejects looks exactly like a file it
//! accepts until it is uploaded.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension};
use wartui_core::cell::{CellId, CellTech, OperatorName};
use wartui_core::engine::{EngineConfig, FleetEngine, Now, StopReason, StorePeaks};
use wartui_core::export::{Bands, ExportFilter, KindStats, SourceStats, bounds, wigle_csv};
use wartui_core::nmea::accuracy_from_hdop;
use wartui_core::position::{Fix, PositionSource};
use wartui_core::record::{
    BatchGap, BridgeSeen, BridgeStatusSeen, Calibration, CalibrationOutcome, CellObservation,
    DeafAction, DeafPair, DeafTier, Heartbeat, HostLink, HostStatus, Listen, NodePanic, NodeSeen,
    Observation, Origin, PowerCycled, RawFrame, Record, ShareChange, SourceId, SourceKind,
    SourceRadio, SourceSeen,
};
use wartui_core::store::{
    CaptureInfo, CaptureProvenance, Checkpoint, EndedBy, RECOVER_DEAF, SCHEMA_VERSION, Store,
    StoreConfig, StoreError, UploadSite, WriteFailure, capture_link, ended_by, fold_wal,
    is_running, is_simulated, last_upload, open_readonly, open_readwrite, record_upload,
};
use wartui_proto::bus::{
    BUS_VERSION, DieTemp, ListenChannel, NodeBoard, NodeBus, RecordKind, Security, Slot, UpType,
    Vdd,
};
use wartui_proto::fan::{FanDuty, FanStats};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{
    BluetoothStatus, BridgeHealth, Central, HostOwner, PairWindow, PowerOutcome, QueueId,
    QueueStat, RadioLinkStats, SupplyStats,
};
use wartui_proto::mac::Mac;
use wartui_proto::plan::{ChannelPool, PlanSettings, Planner, SparseNodes, channel_info};
use wartui_proto::radio_link::{BleCounters, RadioHealth};
use wartui_proto::reset::ResetCause;

const NODE: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x84];
const OTHER: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x85];
const EPOCH_MS: i64 = 1_777_642_477_000;
/// The node-bus slot `NODE` sits in, `A2`.
const SLOT: Slot = Slot::new(0, 1).unwrap();
/// The node-bus slot `OTHER` sits in, `A3`.
const OTHER_SLOT: Slot = Slot::new(0, 2).unwrap();

fn fixed(lat: f64, lon: f64) -> Fix {
    Fix {
        lat: Some(lat),
        lon: Some(lon),
        alt: Some(16.0),
        accuracy: None,
        source: PositionSource::Static,
        at_ms: None,
    }
}

/// Block until `done`, or fail saying what never happened.
///
/// The store's threads are what these tests are watching, and how long one takes is the
/// machine's business rather than the store's: a sleep long enough on a workstation is a
/// coin toss on a loaded CI runner. The cap is only here so a genuine stall fails instead
/// of hanging.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    const CAP: Duration = Duration::from_secs(10);
    let until = std::time::Instant::now() + CAP;
    while !done() {
        assert!(std::time::Instant::now() < until, "waited {CAP:?} for {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn observation(slot: Slot, bssid: [u8; 6], rssi: i16, at_ms: i64, fix: Fix) -> Record {
    Record::Observation(Observation {
        rx_at_ms: at_ms,
        origin: Origin::Node(slot),
        bssid,
        ssid: b"example".to_vec(),
        security: Security::Wpa2Psk,
        channel: 6,
        freq_mhz: Some(2437),
        rssi,
        kind: RecordKind::Wifi,
        rcoi: None,
        mfgr_id: None,
        fix,
        raw_body: Some(b"raw".to_vec()),
    })
}

/// A Bluetooth sighting, otherwise as [`observation`].
fn ble_observation(slot: Slot, bssid: [u8; 6], at_ms: i64, fix: Fix) -> Record {
    let mut record = observation(slot, bssid, -60, at_ms, fix);
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.kind = RecordKind::Ble;
    obs.channel = 0;
    record
}

/// A Wi-Fi sighting on `channel`, at the frequency a node stores for it: the scan table's, or
/// none outside it. Otherwise as [`observation`].
fn on_channel(bssid: [u8; 6], channel: u16, at_ms: i64) -> Record {
    let mut record = observation(SLOT, bssid, -60, at_ms, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.channel = channel;
    obs.freq_mhz = u8::try_from(channel).ok().and_then(channel_info).map(|info| info.center_mhz);
    record
}

/// A store on a fresh temporary database, plus the directory keeping it alive.
fn store(dir: &tempfile::TempDir) -> Store {
    open_at(&dir.path().join("wartui.db"))
}

/// A store on one named path, so a test can read the same database back.
fn open_at(path: &std::path::Path) -> Store {
    let mut config = StoreConfig::new(path);
    // Small and quick, so a test does not sit waiting for a batch window.
    config.batch_rows = 8;
    config.batch_interval = Duration::from_millis(10);
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    Store::create(&config, &info, EPOCH_MS).expect("creating the store")
}

#[test]
fn store_records_bus_version_when_capture_created() {
    let dir = tempfile::tempdir().expect("temp dir");
    store(&dir).close();
    let conn = open_readonly(&dir.path().join("wartui.db")).expect("read-only capture");
    let version: String = conn
        .query_row("SELECT v FROM kv WHERE k = 'capture.bus_version'", [], |r| r.get(0))
        .expect("bus version provenance");
    assert_eq!(version, BUS_VERSION.to_string());
}

#[test]
fn store_omits_scan_table_when_capture_created() {
    let dir = tempfile::tempdir().expect("temp dir");
    store(&dir).close();
    let conn = open_readonly(&dir.path().join("wartui.db")).expect("read-only capture");
    // The scan table is a code constant, so it says nothing about a capture.
    let scan: i64 = conn
        .query_row("SELECT COUNT(*) FROM kv WHERE k = 'capture.scan_channels'", [], |r| r.get(0))
        .expect("scan table count");
    assert_eq!(scan, 0);
}

#[test]
fn store_records_initial_provenance_when_capture_created() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("provenance.db");
    let engine = FleetEngine::new(
        EngineConfig { record_raw: true, ..Default::default() },
        Now { mono: std::time::Instant::now(), unix_ms: EPOCH_MS },
    );
    let provenance = CaptureProvenance {
        host_version: Some("0.1.0".to_owned()),
        host_commit: Some("0123456".to_owned()),
        release_tag: Some("v-test".to_owned()),
        initial_settings: Some(engine.capture_settings()),
    };
    let store = Store::create_with_provenance(
        &StoreConfig::new(&path),
        &CaptureInfo::default(),
        EPOCH_MS,
        &provenance,
    )
    .expect("capture with provenance");
    // Metadata must be committed before the writer has flushed any records.
    let conn = open_readonly(&path).expect("open while writer is running");
    let get = |key| {
        conn.query_row("SELECT v FROM kv WHERE k = ?1", [key], |r| r.get::<_, String>(0))
            .expect("metadata")
    };
    assert_eq!(get("capture.host_version"), "0.1.0");
    assert_eq!(get("capture.host_commit"), "0123456");
    assert_eq!(get("capture.release_tag"), "v-test");
    let settings = get("capture.settings.initial");
    assert!(settings.contains(&format!("at_ms={EPOCH_MS};")), "{settings}");
    assert!(settings.contains(";pool=none;mode=none;record_raw=true;gps=false;"), "{settings}");
    assert!(settings.contains("gps_max_age_ms=5000;"), "{settings}");
    assert!(settings.starts_with("version=2;"), "{settings}");
    assert!(
        settings.ends_with(";ble_slot=none;ble_node=none;planner=none;sparse_nodes=none"),
        "{settings}"
    );
    assert_eq!(store.close().lost(), 0);
}

#[test]
fn store_preserves_settings_order_when_timestamps_repeat_or_reverse() {
    let dir = tempfile::tempdir().expect("temp dir");
    let engine = FleetEngine::new(
        EngineConfig::default(),
        Now { mono: std::time::Instant::now(), unix_ms: EPOCH_MS },
    );
    let settings = engine.capture_settings();
    let records = [EPOCH_MS, EPOCH_MS, EPOCH_MS - 1]
        .into_iter()
        .enumerate()
        .map(|(sequence, at_ms)| Record::CaptureSettings {
            sequence: sequence as u64,
            at_ms,
            settings: wartui_core::record::CaptureSettings {
                gps_max_age: std::time::Duration::from_secs(5 + sequence as u64),
                ..settings
            },
        })
        .collect();
    let conn = write(&dir, records);
    let mut stmt = conn
        .prepare("SELECT k, v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
        .expect("settings query");
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .expect("settings rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("metadata strings");
    assert_eq!(rows.len(), 3);
    for (i, (key, value)) in rows.iter().enumerate() {
        assert_eq!(key, &format!("capture.settings.{i:020}"));
        assert!(value.contains(&format!("gps_max_age_ms={};", 5_000 + i * 1000)), "{value}");
        // Fixed engine timings are no operator's choice, so a settings row leaves them out.
        assert!(!value.contains("timeout") && !value.contains("status_interval"), "{value}");
    }
    assert!(rows[2].1.contains(&format!("at_ms={};", EPOCH_MS - 1)));
    let unknown: i64 = conn
        .query_row("SELECT COUNT(*) FROM kv WHERE k = 'capture.host_commit'", [], |r| r.get(0))
        .expect("unknown host identity");
    assert_eq!(unknown, 0, "a core-created capture must not invent executable identity");
}

/// Write records and close, which is what commits the final batch.
fn write(dir: &tempfile::TempDir, records: Vec<Record>) -> Connection {
    let store = store(dir);
    assert_eq!(store.submit(records), 0, "nothing should have been dropped");
    store.close();
    open_readonly(&dir.path().join("wartui.db")).expect("reopening read-only")
}

fn export(conn: &Connection) -> (String, wartui_core::export::ExportSummary) {
    export_with(conn, &ExportFilter::default())
}

/// Export with an explicit filter, for the tests that pin a window of their
/// own rather than the default one.
fn export_with(
    conn: &Connection,
    filter: &ExportFilter,
) -> (String, wartui_core::export::ExportSummary) {
    let mut out = Vec::new();
    let summary = wigle_csv(conn, filter, &mut out, "0.1.0").expect("exporting");
    (String::from_utf8(out).expect("the CSV is UTF-8"), summary)
}

#[test]
fn store_records_pool_spelling_when_settings_are_written() {
    // Lowercase, and deliberately not `ChannelPool`'s `Display`: captures on
    // disk carry these strings, so the two spellings are separate on purpose.
    let dir = tempfile::tempdir().expect("temp dir");
    let engine = FleetEngine::new(
        EngineConfig::default(),
        Now { mono: std::time::Instant::now(), unix_ms: EPOCH_MS },
    );
    let settings = engine.capture_settings();
    let pools = [None, Some(ChannelPool::Us), Some(ChannelPool::Eu), Some(ChannelPool::All)];
    let records = (0u64..)
        .zip(pools)
        .map(|(sequence, pool)| Record::CaptureSettings {
            sequence,
            at_ms: EPOCH_MS,
            settings: wartui_core::record::CaptureSettings { pool, ..settings },
        })
        .collect();
    let conn = write(&dir, records);
    let mut stmt = conn
        .prepare("SELECT v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
        .expect("settings query");
    let values = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("settings rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("metadata strings");
    // `none` before the bridge has reported a pool.
    for (value, spelling) in values.iter().zip(["none", "us", "eu", "all"]) {
        assert!(value.contains(&format!(";pool={spelling};")), "{value}");
    }
    assert_eq!(values.len(), 4);
}

#[test]
fn store_records_mode_spelling_when_settings_are_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let engine = FleetEngine::new(
        EngineConfig::default(),
        Now { mono: std::time::Instant::now(), unix_ms: EPOCH_MS },
    );
    let settings = engine.capture_settings();
    let modes =
        [None, Some(ScanMode::Stopped), Some(ScanMode::Wifi), Some(ScanMode::WifiBluetooth)];
    let records = (0u64..)
        .zip(modes)
        .map(|(sequence, mode)| Record::CaptureSettings {
            sequence,
            at_ms: EPOCH_MS,
            settings: wartui_core::record::CaptureSettings { mode, ..settings },
        })
        .collect();
    let conn = write(&dir, records);
    let mut stmt = conn
        .prepare("SELECT v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
        .expect("settings query");
    let values = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("settings rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("metadata strings");
    // `none` before the bridge has reported a mode.
    for (value, spelling) in values.iter().zip(["none", "stopped", "wifi", "wifi+bluetooth"]) {
        assert!(value.contains(&format!(";mode={spelling};")), "{value}");
    }
    assert_eq!(values.len(), 4);
}

#[test]
fn store_records_planner_spelling_when_settings_are_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let engine = FleetEngine::new(
        EngineConfig::default(),
        Now { mono: std::time::Instant::now(), unix_ms: EPOCH_MS },
    );
    let settings = engine.capture_settings();
    let even = PlanSettings { planner: Planner::Even, ..PlanSettings::DEFAULT };
    let weighted = |sparse_nodes| PlanSettings { planner: Planner::Weighted, sparse_nodes };
    let planners = std::iter::once(None)
        .chain(std::iter::once(Some(even)))
        .chain(SparseNodes::ALL.into_iter().map(|sparse| Some(weighted(sparse))));
    let records = (0u64..)
        .zip(planners)
        .map(|(sequence, planner)| Record::CaptureSettings {
            sequence,
            at_ms: EPOCH_MS,
            settings: wartui_core::record::CaptureSettings { planner, ..settings },
        })
        .collect();
    let conn = write(&dir, records);
    let mut stmt = conn
        .prepare("SELECT v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
        .expect("settings query");
    let values = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .expect("settings rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("metadata strings");
    // `none` for both before the bridge has reported a planner.
    let spellings = [
        ("none", "none"),
        ("even", "auto"),
        ("weighted", "auto"),
        ("weighted", "1"),
        ("weighted", "2"),
        ("weighted", "3"),
        ("weighted", "4"),
    ];
    for (value, (planner, sparse)) in values.iter().zip(spellings) {
        assert!(value.ends_with(&format!(";planner={planner};sparse_nodes={sparse}")), "{value}");
    }
    assert_eq!(values.len(), spellings.len());
}

#[test]
fn store_records_simulated_flag_when_capture_created() {
    for simulated in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("wartui.db");
        let info = CaptureInfo { notes: None, simulated, link: None, recover_deaf: false };
        Store::create(&StoreConfig::new(&path), &info, EPOCH_MS)
            .expect("creating the store")
            .close();

        let conn = open_readonly(&path).expect("reopening read-only");
        assert_eq!(is_simulated(&conn).expect("the capture row"), simulated);
    }
}

/// A heartbeat from `NODE` in `SLOT` with every field set; tests override what they read.
fn heartbeat() -> Heartbeat {
    Heartbeat {
        node_mac: NODE,
        rx_at_ms: EPOCH_MS,
        counter: 174,
        epoch: 5,
        slot: SLOT,
        wifi_refused: 12,
        ble_refused: 3,
        reset_cause: ResetCause::PowerOn,
        vdd_mv: Some(3304),
        die_temp_c: Some(41),
        heap_free: 40_000,
        heap_used: 24_000,
        heap_high_water: 31_000,
        bus: NodeBus {
            bad_magic: 1,
            bad_crc: 2,
            bad_len: 3,
            gaps: 4,
            early: 5,
            arm_failed: 6,
            inbox_full: 7,
            out_of_order: 8,
            repeats: 9,
            replaced: 10,
            resent: 11,
            undelivered: 12,
            handler_max_us: 13,
            settle_max_us: 14,
        },
        live: true,
    }
}

#[test]
fn store_round_trips_record_when_each_type_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            Record::Node(NodeSeen {
                slot: SLOT,
                mac: NODE,
                first_seen_ms: EPOCH_MS,
                last_seen_ms: EPOCH_MS,
                capabilities: "0.1.0;5g".to_owned(),
            }),
            Record::Heartbeat(Heartbeat { live: false, ..heartbeat() }),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.7749, -122.4194)),
        ],
    );

    let nodes: i64 = conn.query_row("SELECT COUNT(*) FROM node", [], |r| r.get(0)).unwrap();
    let beats: i64 = conn.query_row("SELECT COUNT(*) FROM heartbeat", [], |r| r.get(0)).unwrap();
    let obs: i64 = conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).unwrap();
    assert_eq!((nodes, beats, obs), (1, 1, 1));

    let epoch: i64 = conn.query_row("SELECT epoch FROM heartbeat", [], |r| r.get(0)).unwrap();
    assert_eq!(epoch, 5, "the epoch the heartbeat said the node held");

    let refused: (i64, i64) = conn
        .query_row("SELECT wifi_refused, ble_refused FROM heartbeat", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(refused, (12, 3), "the since-boot counts as the heartbeat carried them");

    let live: bool = conn.query_row("SELECT live FROM heartbeat", [], |r| r.get(0)).unwrap();
    assert!(!live, "replayed from the device's backlog");

    let mac: Vec<u8> = conn.query_row("SELECT mac FROM node", [], |r| r.get(0)).unwrap();
    assert_eq!(mac, NODE.to_vec(), "MACs are stored as six raw bytes, never as text");
    let source: String =
        conn.query_row("SELECT pos_source FROM observation", [], |r| r.get(0)).unwrap();
    assert_eq!(source, "static");

    let slots: (String, String, String) = conn
        .query_row(
            "SELECT node.slot, heartbeat.slot, observation.slot FROM node, heartbeat, observation",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    let a2 = "A2".to_owned();
    assert_eq!(slots, (a2.clone(), a2.clone(), a2), "slots are stored by their text form");
}

/// A phone's Wi-Fi radio, the first host source a capture names.
const PHONE: SourceId = SourceId(2);

/// The `source` row for [`PHONE`], first heard `at_ms`.
fn phone_source(at_ms: i64) -> Record {
    Record::Source(SourceSeen {
        id: PHONE,
        kind: SourceKind::Phone,
        radio: Some(SourceRadio::Wifi),
        name: "Pixel 8".to_owned(),
        capabilities: "2.4;5;6".to_owned(),
        at_ms,
    })
}

/// A Wi-Fi sighting [`PHONE`] heard on 6 GHz channel 37, otherwise as [`observation`].
fn phone_observation(bssid: [u8; 6], at_ms: i64) -> Record {
    let mut record = observation(SLOT, bssid, -60, at_ms, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.origin = Origin::Host(PHONE);
    obs.channel = 37;
    obs.freq_mhz = Some(6135);
    obs.raw_body = None;
    record
}

#[test]
fn store_records_source_row_when_sighting_names_new_source() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            phone_source(EPOCH_MS),
            phone_observation([0xAA; 6], EPOCH_MS),
            // The same source again, later and renamed: its first row stands.
            Record::Source(SourceSeen {
                name: "renamed".to_owned(),
                ..match phone_source(EPOCH_MS + 5_000) {
                    Record::Source(seen) => seen,
                    _ => unreachable!(),
                }
            }),
        ],
    );

    let rows: Vec<(u32, String, Option<String>, String, String, i64)> = conn
        .prepare("SELECT id, kind, radio, name, capabilities, first_seen FROM source")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [(
            2,
            "phone".to_owned(),
            Some("wifi".to_owned()),
            "Pixel 8".to_owned(),
            "2.4;5;6".to_owned(),
            EPOCH_MS
        )]
    );
    let (source, freq): (u32, Option<u16>) = conn
        .query_row("SELECT source, freq_mhz FROM observation", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((source, freq), (2, Some(6135)));
}

#[test]
fn store_records_fleet_source_with_null_radio_when_fleet_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            Record::Source(SourceSeen {
                id: SourceId::FLEET,
                kind: SourceKind::Fleet,
                radio: None,
                name: "fleet".to_owned(),
                capabilities: "1.0.0".to_owned(),
                at_ms: EPOCH_MS,
            }),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
        ],
    );

    let (kind, radio): (String, Option<String>) = conn
        .query_row("SELECT kind, radio FROM source WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((kind.as_str(), radio), ("fleet", None), "the fleet's nodes do both radios");
    let source: u32 = conn.query_row("SELECT source FROM observation", [], |r| r.get(0)).unwrap();
    assert_eq!(source, SourceId::FLEET.0);
}

#[test]
fn store_keeps_sighting_when_its_source_row_is_not_written() {
    // `observation.source` carries no foreign key: a sighting whose source row is missing must
    // not fail its batch, which would lose every row in it.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            phone_observation([0xAA; 6], EPOCH_MS),
            observation(SLOT, [0xBB; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
        ],
    );

    let rows: i64 = conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 2);
}

#[test]
fn store_keeps_slot_null_when_sighting_comes_from_host_source() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![phone_source(EPOCH_MS), phone_observation([0xAA; 6], EPOCH_MS)]);

    let (slot, raw_body): (Option<String>, Option<Vec<u8>>) = conn
        .query_row("SELECT slot, raw_body FROM observation", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((slot, raw_body), (None, None), "a slot names a node, and raw_body a node record");
}

#[test]
fn store_keeps_freq_mhz_null_when_node_channel_is_outside_scan_table() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut outside = on_channel([0xAA; 6], 200, EPOCH_MS);
    let Record::Observation(obs) = &mut outside else { unreachable!() };
    obs.freq_mhz = None;
    let mut inside = on_channel([0xBB; 6], 36, EPOCH_MS);
    let Record::Observation(obs) = &mut inside else { unreachable!() };
    obs.freq_mhz = Some(5180);
    let conn = write(&dir, vec![outside, inside]);

    let rows: Vec<(u16, Option<u16>)> = conn
        .prepare("SELECT channel, freq_mhz FROM observation ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, [(200, None), (36, Some(5180))]);
}

/// Asserts that the one row in `table` has no NULL column and that no column declares a default.
/// A column the insert omits shows up as NULL or as its default, so together they prove the
/// insert names every column.
fn assert_insert_names_every_column(conn: &Connection, table: &str) {
    let columns: Vec<String> = conn
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!columns.is_empty(), "the {table} table has columns");
    for column in &columns {
        let null: bool = conn
            .query_row(&format!("SELECT \"{column}\" IS NULL FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert!(!null, "the {table} insert leaves `{column}` NULL");
    }

    let defaulted: Vec<String> = conn
        .prepare(&format!(
            "SELECT name FROM pragma_table_info('{table}') WHERE dflt_value IS NOT NULL"
        ))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(defaulted.is_empty(), "{table} columns declare a default: {defaulted:?}");
}

#[test]
fn store_writes_every_heartbeat_column_when_heartbeat_recorded() {
    // The record sets every field, so any column the insert omits shows up as NULL or as a
    // default.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![Record::Heartbeat(heartbeat())]);
    assert_insert_names_every_column(&conn, "heartbeat");
}

#[test]
fn store_writes_slot_and_reset_cause_when_heartbeat_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let slot = Slot::new(1, 6).unwrap();
    let conn = write(
        &dir,
        vec![Record::Heartbeat(Heartbeat {
            slot,
            reset_cause: ResetCause::Brownout,
            ..heartbeat()
        })],
    );
    let row: (String, String) = conn
        .query_row("SELECT slot, reset_cause FROM heartbeat", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(row, ("B7".to_owned(), "brownout".to_owned()), "the slot and the cause by name");
}

#[test]
fn store_writes_health_readings_when_heartbeat_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let beat =
        |vdd_mv, die_temp_c| Record::Heartbeat(Heartbeat { vdd_mv, die_temp_c, ..heartbeat() });
    let conn = write(&dir, vec![beat(Some(3304), Some(41)), beat(None, None)]);
    let rows: Vec<(Option<i64>, Option<i64>)> = conn
        .prepare("SELECT vdd_mv, die_temp_c FROM heartbeat ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    // A failed read is NULL rather than a sentinel a query would average in.
    assert_eq!(rows, vec![(Some(3304), Some(41)), (None, None)]);
}

#[test]
fn store_writes_heap_free_when_heartbeat_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![Record::Heartbeat(Heartbeat { heap_free: 37_120, ..heartbeat() })]);
    let heap_free: i64 =
        conn.query_row("SELECT heap_free FROM heartbeat", [], |r| r.get(0)).unwrap();
    assert_eq!(heap_free, 37_120);
}

#[test]
fn store_writes_heap_use_when_heartbeat_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![Record::Heartbeat(Heartbeat {
            heap_used: 61_000,
            heap_high_water: u32::MAX,
            ..heartbeat()
        })],
    );
    let row: (i64, i64) = conn
        .query_row("SELECT heap_used, heap_high_water FROM heartbeat", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(row, (61_000, i64::from(u32::MAX)), "unsigned, never negative");
}

#[test]
fn store_writes_each_bus_counter_to_its_column_when_heartbeat_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut beat = heartbeat();
    beat.bus.undelivered = u16::MAX;
    let bus = beat.bus;
    let conn = write(&dir, vec![Record::Heartbeat(beat)]);
    let row: Vec<i64> = conn
        .query_row(
            "SELECT bus_bad_magic, bus_bad_crc, bus_bad_len, bus_gaps, bus_early, bus_arm_failed,
                    bus_inbox_full, bus_out_of_order, bus_repeats, bus_replaced, bus_resent,
                    bus_undelivered, bus_handler_max_us, bus_settle_max_us
             FROM heartbeat",
            [],
            |r| (0..14).map(|i| r.get(i)).collect(),
        )
        .unwrap();
    // `heartbeat()` gives every field its own value, so two swapped columns fail here.
    let want = [
        bus.bad_magic,
        bus.bad_crc,
        bus.bad_len,
        bus.gaps,
        bus.early,
        bus.arm_failed,
        bus.inbox_full,
        bus.out_of_order,
        bus.repeats,
        bus.replaced,
        bus.resent,
        bus.undelivered,
        bus.handler_max_us,
        bus.settle_max_us,
    ]
    .map(i64::from);
    assert_eq!(row, want);
}

#[test]
fn store_writes_every_node_column_when_node_recorded() {
    // The record sets every field, so any column the insert omits shows up as NULL or as a
    // default.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![Record::Node(NodeSeen {
            slot: SLOT,
            mac: NODE,
            first_seen_ms: EPOCH_MS,
            last_seen_ms: EPOCH_MS,
            capabilities: "0.1.0;5g".to_owned(),
        })],
    );
    assert_insert_names_every_column(&conn, "node");
}

#[test]
fn store_writes_every_raw_frame_column_when_raw_frame_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![Record::Raw(RawFrame {
            rx_at_ms: EPOCH_MS,
            slot: SLOT,
            kind: UpType::Sightings.as_u8(),
            bytes: vec![1, 2, 3],
        })],
    );
    assert_insert_names_every_column(&conn, "raw_frame");
    let row: (String, u8, Vec<u8>) = conn
        .query_row("SELECT slot, kind, bytes FROM raw_frame", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(row, ("A2".to_owned(), UpType::Sightings.as_u8(), vec![1, 2, 3]));
}

/// A status reply carrying `queues` and `radio_link`, the rest of it fixed.
fn bridge_status(queues: &[QueueStat], radio_link: RadioLinkStats) -> Record {
    let fan = Some(FanStats { duty: FanDuty::new(40).expect("in range"), rpm: Some(1830) });
    bridge_status_with_fan(queues, radio_link, fan)
}

/// [`bridge_status`] with `fan` in place of its fan.
fn bridge_status_with_fan(
    queues: &[QueueStat],
    radio_link: RadioLinkStats,
    fan: Option<FanStats>,
) -> Record {
    Record::BridgeStatus(BridgeStatusSeen {
        rx_at_ms: EPOCH_MS + 5_000,
        rx_count: 4_000_000_000,
        dropped_tx: 1305,
        uptime_ms: 3_240_000,
        host_frames: 3_999_999_000,
        rx_oversize: 42,
        queues: queues.iter().copied().collect(),
        radio_link,
        host_uart_errors: 4_000_000_003,
        fan,
        // Out now, after a loss and a return, each time past `i32::MAX`.
        supply: Some(SUPPLY),
        // A1, A3 and B3, and the top bit, so the column holds the whole u32.
        slots_present: 0x8000_0205,
        bluetooth: BLUETOOTH,
        health: HEALTH,
    })
}

/// A node supply lost 7 times, back once and out again.
const SUPPLY: SupplyStats = SupplyStats {
    lost: 7,
    lost_at_ms: Some(4_000_000_009),
    back_at_ms: Some(4_000_000_007),
    out: true,
};

/// Both chips' readings, every figure distinct.
const HEALTH: BridgeHealth = BridgeHealth {
    p4_die_temp: DieTemp::from_c(51),
    radio: Some(RadioHealth {
        die_temp: DieTemp::from_c(-3),
        vdd: Vdd::from_mv(3_304),
        heap_used: 40_000,
        heap_free: 4_000_000_005,
        heap_high_water: 41_000,
    }),
};

/// A bonded host on an encrypted 2M link holding the bridge, every counter distinct.
const BLUETOOTH: BluetoothStatus = BluetoothStatus {
    owner: HostOwner::Bluetooth,
    bonds: 2,
    window: PairWindow::Open { secs: 87 },
    central: Some(Central { encrypted: true, bonded: true, mtu: 247, phy: 2, interval_us: 30_000 }),
    counters: BleCounters {
        pairings: 3,
        failed_pairings: 4,
        unbonded_kicks: 5,
        last_disconnect: 0x13,
        resynced_bytes: 4_000_000_004,
        dropped_writes: 6,
        phy: 2,
        interval_us: 30_000,
    },
    wardrive_esp: false,
};

const RADIO_LINK: RadioLinkStats = RadioLinkStats {
    packets: 4_000_000_001,
    crc_fail: 1,
    bad_magic: 2,
    seq_gap: 3,
    uart_errors: 4,
    radio_crc_fail: 5,
    radio_bad_magic: 6,
    radio_seq_gap: 7,
    radio_uart_errors: 8,
};

const QUEUES: [QueueStat; 2] = [
    QueueStat {
        queue: QueueId::HostBulk,
        capacity: 262_144,
        high_water: 4_000_000_002,
        dropped: 9,
    },
    QueueStat { queue: QueueId::NodeDown, capacity: 32, high_water: 20, dropped: 0 },
];

#[test]
fn store_round_trips_every_column_when_bridge_status_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![bridge_status(&QUEUES, RADIO_LINK)]);
    assert_insert_names_every_column(&conn, "bridge_status");

    let row: (i64, i64, i64, i64, i64, i64) = conn
        .query_row(
            "SELECT rx_at, rx_count, dropped_tx, uptime_ms, host_frames, rx_oversize
             FROM bridge_status",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .unwrap();
    assert_eq!(row, (EPOCH_MS + 5_000, 4_000_000_000, 1305, 3_240_000, 3_999_999_000, 42));

    let radio_link: Vec<i64> = conn
        .query_row(
            "SELECT radio_link_packets, radio_link_crc_fail, radio_link_bad_magic,
                    radio_link_seq_gap, radio_link_uart_errors,
                    radio_link_radio_crc_fail, radio_link_radio_bad_magic, radio_link_radio_seq_gap,
                    radio_link_radio_uart_errors
             FROM bridge_status",
            [],
            |r| (0..9).map(|i| r.get(i)).collect(),
        )
        .unwrap();
    assert_eq!(radio_link, [4_000_000_001, 1, 2, 3, 4, 5, 6, 7, 8]);
    let host_uart: i64 =
        conn.query_row("SELECT host_uart_errors FROM bridge_status", [], |r| r.get(0)).unwrap();
    assert_eq!(host_uart, 4_000_000_003);
    let fan: (Option<i64>, Option<i64>) = conn
        .query_row("SELECT fan_duty, fan_rpm FROM bridge_status", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(fan, (Some(40), Some(1830)));
    let supply: (i64, i64, i64, bool) = conn
        .query_row(
            "SELECT supply_lost, supply_lost_at_ms, supply_back_at_ms, supply_out
             FROM bridge_status",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(supply, (7, 4_000_000_009, 4_000_000_007, true));
    let present: i64 =
        conn.query_row("SELECT slots_present FROM bridge_status", [], |r| r.get(0)).unwrap();
    assert_eq!(present, 0x8000_0205);
    let health: Vec<i64> = conn
        .query_row(
            "SELECT p4_die_temp_c, c6_die_temp_c, c6_vdd_mv, c6_heap_used, c6_heap_free,
                    c6_heap_high_water
             FROM bridge_status",
            [],
            |r| (0..6).map(|i| r.get(i)).collect(),
        )
        .unwrap();
    assert_eq!(health, [51, -3, 3_304, 40_000, 4_000_000_005, 41_000]);
}

#[test]
fn store_writes_null_health_columns_when_bridge_has_no_readings() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut none = bridge_status(&[], RADIO_LINK);
    let mut failed = bridge_status(&[], RADIO_LINK);
    let Record::BridgeStatus(seen) = &mut none else { unreachable!() };
    seen.health = BridgeHealth::default();
    // Both reads failed, and the C6 reported anyway.
    let Record::BridgeStatus(seen) = &mut failed else { unreachable!() };
    seen.health = BridgeHealth { p4_die_temp: DieTemp::NONE, radio: Some(RadioHealth::default()) };
    let conn = write(&dir, vec![none, failed]);
    type Row = (Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT p4_die_temp_c, c6_die_temp_c, c6_vdd_mv, c6_heap_used, c6_heap_free,
                    c6_heap_high_water
             FROM bridge_status ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [(None, None, None, None, None, None), (None, None, None, Some(0), Some(0), Some(0))]
    );
}

#[test]
fn store_writes_null_fan_columns_when_bridge_has_no_carrier_or_no_reading_yet() {
    let dir = tempfile::tempdir().expect("temp dir");
    let unread = Some(FanStats { duty: FanDuty::FULL, rpm: None });
    let conn = write(
        &dir,
        vec![
            bridge_status_with_fan(&[], RADIO_LINK, None),
            bridge_status_with_fan(&[], RADIO_LINK, unread),
        ],
    );
    let rows: Vec<(Option<i64>, Option<i64>)> = conn
        .prepare("SELECT fan_duty, fan_rpm FROM bridge_status ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, [(None, None), (Some(100), None)]);
}

#[test]
fn store_writes_null_supply_columns_when_bridge_has_no_carrier_or_no_return_yet() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut none = bridge_status(&[], RADIO_LINK);
    let Record::BridgeStatus(seen) = &mut none else { unreachable!() };
    seen.supply = None;
    let mut out = bridge_status(&[], RADIO_LINK);
    let Record::BridgeStatus(seen) = &mut out else { unreachable!() };
    seen.supply =
        Some(SupplyStats { lost: 1, lost_at_ms: Some(60_000), back_at_ms: None, out: true });
    let conn = write(&dir, vec![none, out]);
    type Row = (Option<i64>, Option<i64>, Option<i64>, Option<bool>);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT supply_lost, supply_lost_at_ms, supply_back_at_ms, supply_out
             FROM bridge_status ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, [(None, None, None, None), (Some(1), Some(60_000), None, Some(true))]);
}

#[test]
fn store_writes_queue_rows_when_bridge_status_carries_queues() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn =
        write(&dir, vec![bridge_status(&[], RADIO_LINK), bridge_status(&QUEUES, RADIO_LINK)]);

    let parent: i64 =
        conn.query_row("SELECT MAX(id) FROM bridge_status", [], |r| r.get(0)).unwrap();
    let rows: Vec<(i64, String, i64, i64, i64)> = conn
        .prepare(
            "SELECT status_id, queue, capacity, high_water, dropped FROM bridge_queue
             ORDER BY rowid",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    // Both rows hang off the second reply; the first carried none.
    assert_eq!(
        rows,
        [
            (parent, "host-bulk".to_owned(), 262_144, 4_000_000_002, 9),
            (parent, "node-down".to_owned(), 32, 20, 0),
        ]
    );
}

#[test]
fn store_round_trips_every_column_when_bluetooth_section_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![bridge_status(&QUEUES, RADIO_LINK)]);
    // With a central and the window open, nothing is NULL.
    assert_insert_names_every_column(&conn, "bridge_bluetooth");

    let parent: i64 = conn.query_row("SELECT id FROM bridge_status", [], |r| r.get(0)).unwrap();
    let row: (i64, String, i64, String, i64) = conn
        .query_row(
            "SELECT status_id, owner, bonds, pair_window, pair_window_secs FROM bridge_bluetooth",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(row, (parent, "bluetooth".to_owned(), 2, "open".to_owned(), 87));
    let central: Vec<i64> = conn
        .query_row(
            "SELECT central_encrypted, central_bonded, central_mtu, central_phy,
                    central_interval_us
             FROM bridge_bluetooth",
            [],
            |r| (0..5).map(|i| r.get(i)).collect(),
        )
        .unwrap();
    assert_eq!(central, [1, 1, 247, 2, 30_000]);
    let counters: Vec<i64> = conn
        .query_row(
            "SELECT pairings, failed_pairings, unbonded_kicks, last_disconnect, resynced_bytes,
                    dropped_writes, phy, interval_us
             FROM bridge_bluetooth",
            [],
            |r| (0..8).map(|i| r.get(i)).collect(),
        )
        .unwrap();
    assert_eq!(counters, [3, 4, 5, 0x13, 4_000_000_004, 6, 2, 30_000]);
}

#[test]
fn store_writes_null_central_columns_when_no_central_is_connected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut closed = bridge_status(&[], RADIO_LINK);
    let mut until_bonded = bridge_status(&[], RADIO_LINK);
    for (record, window) in
        [(&mut closed, PairWindow::Closed), (&mut until_bonded, PairWindow::UntilBonded)]
    {
        let Record::BridgeStatus(seen) = record else { unreachable!() };
        seen.bluetooth =
            BluetoothStatus { owner: HostOwner::Usb, window, ..BluetoothStatus::default() };
    }
    let conn = write(&dir, vec![closed, until_bonded]);
    type Row = (String, String, Option<i64>, Option<i64>, Option<i64>, Option<i64>);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT owner, pair_window, pair_window_secs, central_encrypted, central_mtu,
                    central_interval_us
             FROM bridge_bluetooth ORDER BY status_id",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            ("usb".to_owned(), "closed".to_owned(), None, None, None, None),
            ("usb".to_owned(), "until-bonded".to_owned(), None, None, None, None),
        ]
    );
}

#[test]
fn store_records_link_when_capture_created() {
    for (link, stored) in [
        (Some(HostLink::Usb), Some("usb")),
        (Some(HostLink::Bluetooth), Some("bluetooth")),
        // No device. Apart from NULL, which is the simulator's.
        (Some(HostLink::None), Some("none")),
        (None, None),
    ] {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("wartui.db");
        let info =
            CaptureInfo { notes: None, simulated: link.is_none(), link, recover_deaf: false };
        Store::create(&StoreConfig::new(&path), &info, EPOCH_MS).expect("creating").close();
        let conn = open_readonly(&path).expect("reopening");
        let column: Option<String> =
            conn.query_row("SELECT link FROM capture", [], |r| r.get(0)).unwrap();
        assert_eq!(column.as_deref(), stored);
        assert_eq!(capture_link(&conn).unwrap(), link);
    }
}

fn host_status(
    throttled: Option<u32>,
    soc_temp_mc: Option<i32>,
    battery_mv: Option<i32>,
    battery_ma: Option<i32>,
    battery_pct: Option<u8>,
) -> HostStatus {
    HostStatus {
        at_ms: EPOCH_MS + 5_000,
        frames: 1,
        duplicate_batches: 2,
        garbled: 3,
        undecodable: 4,
        incompatible: 5,
        lag_peak_us: 9,
        store_written: 10,
        store_dropped: 11,
        store_queue_peak: 12,
        store_commit_peak_us: 13,
        throttled,
        soc_temp_mc,
        battery_mv,
        battery_ma,
        battery_pct,
    }
}

#[test]
fn store_round_trips_every_column_when_host_status_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            Record::HostStatus(host_status(
                Some(0x50005),
                Some(61_234),
                Some(4_185),
                Some(-21),
                Some(76),
            )),
            Record::HostStatus(host_status(None, None, None, None, None)),
        ],
    );

    let mut stmt = conn
        .prepare(
            "SELECT at, frames, duplicate_batches, garbled, undecodable, incompatible,
                    lag_peak_us, store_written, store_dropped, store_queue_peak,
                    store_commit_peak_us, throttled, soc_temp_mc, battery_mv, battery_ma,
                    battery_pct
             FROM host_status ORDER BY id",
        )
        .unwrap();
    let rows: Vec<HostStatus> = stmt
        .query_map([], |r| {
            let count = |i| r.get::<_, i64>(i).map(|v| u64::try_from(v).unwrap());
            Ok(HostStatus {
                at_ms: r.get(0)?,
                frames: count(1)?,
                duplicate_batches: count(2)?,
                garbled: count(3)?,
                undecodable: count(4)?,
                incompatible: count(5)?,
                lag_peak_us: count(6)?,
                store_written: count(7)?,
                store_dropped: count(8)?,
                store_queue_peak: count(9)?,
                store_commit_peak_us: count(10)?,
                throttled: r.get(11)?,
                soc_temp_mc: r.get(12)?,
                battery_mv: r.get(13)?,
                battery_ma: r.get(14)?,
                battery_pct: r.get(15)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![
            host_status(Some(0x50005), Some(61_234), Some(4_185), Some(-21), Some(76)),
            host_status(None, None, None, None, None)
        ],
        "NULL health reads back as None"
    );
}

#[test]
fn store_round_trips_every_column_when_batch_gap_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![Record::BatchGap(BatchGap {
            slot: SLOT,
            rx_at_ms: EPOCH_MS + 7_000,
            after_seq: 65535,
            seq: 2,
            lost: 2,
        })],
    );

    let row: (String, i64, i64, i64, i64) = conn
        .query_row("SELECT slot, rx_at, after_seq, seq, lost FROM batch_gap", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap();
    assert_eq!(row, ("A2".to_owned(), EPOCH_MS + 7_000, 65535, 2, 2));
}

#[test]
fn store_round_trips_every_column_when_node_panic_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let panic = |reset_cause| {
        Record::NodePanic(NodePanic {
            node_mac: NODE,
            rx_at_ms: EPOCH_MS + 7_000,
            slot: SLOT,
            reset_cause,
            message: "src/main.rs:9:5: oops".to_owned(),
        })
    };
    let conn = write(&dir, vec![panic(Some(ResetCause::Software)), panic(None)]);

    type Row = (Vec<u8>, i64, String, Option<String>, String);
    let rows: Vec<Row> = conn
        .prepare("SELECT node_mac, rx_at, slot, reset_cause, message FROM node_panic ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let row = |cause: Option<&str>| {
        (
            NODE.to_vec(),
            EPOCH_MS + 7_000,
            "A2".to_owned(),
            cause.map(str::to_owned),
            "src/main.rs:9:5: oops".to_owned(),
        )
    };
    // No heartbeat yet stores no cause, rather than a guess.
    assert_eq!(rows, [row(Some(ResetCause::Software.as_str())), row(None)]);
}

#[test]
fn store_writes_row_per_channel_when_listen_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let heard = ListenChannel {
        channel: 6,
        dwells: 40,
        frames: 10_000,
        beacons: 1_000,
        weakest_rssi: Some(-80),
        noise_floor_min: Some(-97),
        noise_floor_max: Some(-95),
    };
    let deaf = ListenChannel {
        channel: 165,
        dwells: 3,
        frames: 0,
        beacons: 0,
        weakest_rssi: None,
        noise_floor_min: None,
        noise_floor_max: None,
    };
    let conn = write(
        &dir,
        vec![Record::Listen(Listen {
            node_mac: NODE,
            rx_at_ms: EPOCH_MS + 7_000,
            slot: SLOT,
            channels: vec![heard, deaf],
        })],
    );

    type Row = (Vec<u8>, i64, String, i64, i64, i64, i64, Option<i64>, Option<i64>, Option<i64>);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT node_mac, rx_at, slot, channel, dwells, frames, beacons, weakest_rssi,
                    noise_floor_min, noise_floor_max
             FROM listen ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let at = EPOCH_MS + 7_000;
    assert_eq!(
        rows,
        [
            (
                NODE.to_vec(),
                at,
                "A2".to_owned(),
                6,
                40,
                10_000,
                1_000,
                Some(-80),
                Some(-97),
                Some(-95)
            ),
            // A channel that received nothing has no readings, rather than zeros.
            (NODE.to_vec(), at, "A2".to_owned(), 165, 3, 0, 0, None, None, None),
        ]
    );
}

#[test]
fn store_round_trips_deaf_pair_and_power_cycle_when_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            Record::DeafPair(DeafPair {
                rx_at_ms: EPOCH_MS + 1_000,
                slot: SLOT,
                node_mac: NODE,
                channel: 48,
                dwells: 1_000,
                frames: 64,
                weakest_rssi: Some(-81),
                tier: DeafTier::Frames,
                action: DeafAction::Calibrate,
            }),
            Record::DeafPair(DeafPair {
                rx_at_ms: EPOCH_MS + 2_000,
                slot: OTHER_SLOT,
                node_mac: OTHER,
                channel: 6,
                dwells: 2_400,
                frames: 7,
                weakest_rssi: None,
                tier: DeafTier::FewFrames,
                action: DeafAction::None,
            }),
            Record::PowerCycle(PowerCycled {
                rx_at_ms: EPOCH_MS + 3_000,
                slot: SLOT,
                outcome: PowerOutcome::Done,
            }),
            Record::PowerCycle(PowerCycled {
                rx_at_ms: EPOCH_MS + 4_000,
                slot: OTHER_SLOT,
                outcome: PowerOutcome::NotDriven,
            }),
            Record::PowerCycle(PowerCycled {
                rx_at_ms: EPOCH_MS + 5_000,
                slot: SLOT,
                outcome: PowerOutcome::Failed,
            }),
            Record::PowerCycle(PowerCycled {
                rx_at_ms: EPOCH_MS + 6_000,
                slot: SLOT,
                outcome: PowerOutcome::NoCarrier,
            }),
        ],
    );

    type Pair = (i64, String, Vec<u8>, i64, i64, i64, Option<i64>, String, String);
    let pairs: Vec<Pair> = conn
        .prepare(
            "SELECT rx_at, slot, node_mac, channel, dwells, frames, weakest_rssi, tier, action
             FROM deaf_pair ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        pairs,
        [
            (
                EPOCH_MS + 1_000,
                "A2".to_owned(),
                NODE.to_vec(),
                48,
                1_000,
                64,
                Some(-81),
                "frames".to_owned(),
                "calibrate".to_owned()
            ),
            (
                EPOCH_MS + 2_000,
                "A3".to_owned(),
                OTHER.to_vec(),
                6,
                2_400,
                7,
                None,
                "few_frames".to_owned(),
                "none".to_owned()
            ),
        ]
    );

    let cycles: Vec<(i64, String, String)> = conn
        .prepare("SELECT rx_at, slot, outcome FROM power_cycle ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let row =
        |at: i64, slot: &str, outcome: &str| (EPOCH_MS + at, slot.to_owned(), outcome.to_owned());
    assert_eq!(
        cycles,
        [
            row(3_000, "A2", "done"),
            row(4_000, "A3", "not_driven"),
            row(5_000, "A2", "failed"),
            row(6_000, "A2", "no_carrier"),
        ]
    );
}

#[test]
fn store_round_trips_each_calibration_outcome_when_written() {
    let outcomes = [
        (CalibrationOutcome::Calibrated, "calibrated", Some(45)),
        (CalibrationOutcome::NotCalibrated, "not_calibrated", Some(43)),
        (CalibrationOutcome::RadioOff, "radio_off", None),
        (CalibrationOutcome::Updating, "updating", None),
        (CalibrationOutcome::Undelivered, "undelivered", None),
        (CalibrationOutcome::NoAnswer, "no_answer", None),
        (CalibrationOutcome::LinkLost, "link_lost", None),
        (CalibrationOutcome::Restarted, "restarted", None),
    ];
    let dir = tempfile::tempdir().expect("temp dir");
    let records = outcomes.map(|(outcome, _, took_ms)| {
        Record::Calibration(Calibration {
            rx_at_ms: EPOCH_MS + 1_000,
            slot: SLOT,
            node_mac: NODE,
            outcome,
            took_ms,
        })
    });
    let conn = write(&dir, records.to_vec());

    type Row = (i64, String, Vec<u8>, String, Option<u16>);
    let rows: Vec<Row> = conn
        .prepare("SELECT rx_at, slot, node_mac, outcome, took_ms FROM calibration ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let want = outcomes.map(|(_, outcome, took_ms)| {
        (EPOCH_MS + 1_000, "A2".to_owned(), NODE.to_vec(), outcome.to_owned(), took_ms)
    });
    assert_eq!(rows, want);
}

#[test]
fn store_records_recover_deaf_when_capture_created() {
    for recover_deaf in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("wartui.db");
        let info = CaptureInfo { recover_deaf, ..CaptureInfo::default() };
        Store::create(&StoreConfig::new(&path), &info, EPOCH_MS).expect("creating").close();
        let conn = open_readonly(&path).expect("read-only capture");
        let value: String = conn
            .query_row("SELECT v FROM kv WHERE k = ?1", [RECOVER_DEAF], |r| r.get(0))
            .expect("the setting");
        assert_eq!(value, recover_deaf.to_string());
    }
}

/// A heartbeat's `node` record for `mac` in `SLOT`.
fn node_seen(mac: Mac, first_seen_ms: i64, last_seen_ms: i64, capabilities: &str) -> Record {
    Record::Node(NodeSeen {
        slot: SLOT,
        mac,
        first_seen_ms,
        last_seen_ms,
        capabilities: capabilities.to_owned(),
    })
}

/// Every `node` row in `rowid` order: slot, MAC, first and last seen, capabilities.
fn node_rows(conn: &Connection) -> Vec<(String, Vec<u8>, i64, i64, String)> {
    conn.prepare("SELECT slot, mac, first_seen, last_seen, capabilities FROM node ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn store_updates_node_row_when_same_board_heartbeats_again() {
    // A board reflashed mid-run says so in its next heartbeat, and the row follows it.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            node_seen(NODE, EPOCH_MS, EPOCH_MS, "0.1.0;5g"),
            // A `first_seen` the upsert must not take.
            node_seen(NODE, EPOCH_MS + 30_000, EPOCH_MS + 60_000, "0.2.0;5g"),
        ],
    );
    let a2 = "A2".to_owned();
    assert_eq!(
        node_rows(&conn),
        [(a2, NODE.to_vec(), EPOCH_MS, EPOCH_MS + 60_000, "0.2.0;5g".to_owned())],
        "one row, its first_seen kept"
    );
}

#[test]
fn store_adds_node_row_when_another_board_heartbeats_from_slot() {
    // Another board in a slot is another chip after a carrier power cycle: its own row, and the
    // later row names the slot's latest board.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            node_seen(NODE, EPOCH_MS, EPOCH_MS, "0.1.0;5g"),
            node_seen(OTHER, EPOCH_MS + 60_000, EPOCH_MS + 60_000, "0.1.0"),
        ],
    );
    let macs: Vec<Vec<u8>> = node_rows(&conn).into_iter().map(|row| row.1).collect();
    assert_eq!(macs, [NODE.to_vec(), OTHER.to_vec()], "in rowid order");
    let latest: Vec<u8> = conn
        .query_row("SELECT mac, MAX(rowid) FROM node WHERE slot = 'A2'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(latest, OTHER.to_vec());
}

#[test]
fn store_keeps_every_sighting_when_bssid_repeats() {
    // Two nodes seeing one access point is coverage data, not a duplicate.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -70, EPOCH_MS, fixed(37.0, -122.0)),
            observation(OTHER_SLOT, [0xAA; 6], -50, EPOCH_MS + 1000, fixed(38.0, -123.0)),
        ],
    );

    let rows: i64 = conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 2);
}

#[test]
fn wigle_csv_takes_strongest_sighting_and_earliest_first_seen_when_heard_twice() {
    // The strongest signal is the sighting closest to the transmitter, and
    // `FirstSeen` comes from a different row — hence the window query.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -70, EPOCH_MS, fixed(37.0, -122.0)),
            observation(OTHER_SLOT, [0xAA; 6], -50, EPOCH_MS + 60_000, fixed(38.5, -123.5)),
        ],
    );

    let (csv, summary) = export(&conn);
    let row = csv.lines().nth(2).expect("one data row");

    assert_eq!(summary.rows, 1);
    assert!(row.contains("38.5,-123.5"), "the strongest sighting's position: {row}");
    assert!(row.contains(",-50,"), "and its RSSI: {row}");
    assert!(row.starts_with("AA:AA:AA:AA:AA:AA,"));
    assert!(row.contains("2026-05-01 13:34:37"), "the earliest sighting's time: {row}");
}

#[test]
fn wigle_csv_writes_pre_header_and_header_when_exporting() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![]);
    let (csv, _) = export(&conn);
    let mut lines = csv.lines();

    let pre_header = lines.next().expect("pre-header");
    assert!(pre_header.starts_with("WigleWifi-1.6,appRelease=0.1.0,"));
    assert!(pre_header.ends_with("star=Sol,body=3,subBody=0"), "{pre_header}");
    assert_eq!(
        lines.next().expect("column header"),
        "MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,\
         CurrentLatitude,CurrentLongitude,AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type"
    );
}

#[test]
fn wigle_csv_counts_unpositioned_when_no_fix() {
    // Not an error and not silent: the operator needs to know how much of a capture
    // is waiting on a GPS before uploading.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xBA; 6], -60, EPOCH_MS, Fix::none()),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!((summary.rows, summary.unpositioned), (1, 1));
    assert!(!csv.contains("BA:BA:BA:BA:BA:BA"));
}

#[test]
fn wigle_csv_prefers_positioned_sighting_when_stronger_one_unfixed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            // The strongest sighting has no position, so it cannot be the one
            // submitted; the weaker positioned one still can.
            observation(SLOT, [0xAA; 6], -40, EPOCH_MS, Fix::none()),
            observation(SLOT, [0xAA; 6], -80, EPOCH_MS + 1000, fixed(37.0, -122.0)),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!((summary.rows, summary.unpositioned), (1, 0));
    assert!(csv.lines().nth(2).expect("a row").contains(",-80,37,-122,"));
}

#[test]
fn wigle_csv_quotes_ssid_when_it_holds_comma_or_quote() {
    // The node firmware replaces commas in SSIDs, but the export must not depend on
    // that: the store also holds text from older captures.
    let dir = tempfile::tempdir().expect("temp dir");
    let mut awkward = observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut awkward else { unreachable!() };
    obs.ssid = br#"cafe, "the" one"#.to_vec();
    let conn = write(&dir, vec![awkward]);

    let (csv, _) = export(&conn);
    assert!(
        csv.contains(r#""cafe, ""the"" one""#),
        "the SSID should be quoted and its quotes doubled: {csv}"
    );
}

#[test]
fn wigle_csv_writes_accuracy_without_float_noise() {
    // Accuracies from the parser's own conversion, so the noise is real: HDOP 1.32 gives
    // 6.6000000000000005 and 0.53 gives 2.6500000000000004 in f64.
    let dir = tempfile::tempdir().expect("temp dir");
    let mut first = fixed(37.0, -122.0);
    first.accuracy = Some(accuracy_from_hdop(1.32));
    let mut second = fixed(37.0, -122.0);
    second.accuracy = Some(accuracy_from_hdop(0.53));
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, first),
            observation(SLOT, [0xCC; 6], -60, EPOCH_MS, second),
        ],
    );

    let (csv, _) = export(&conn);
    // `AccuracyMeters` is the eleventh column; no field before it holds a comma here.
    let accuracy = |bssid: &str| {
        let row = csv.lines().find(|line| line.starts_with(bssid)).expect("a row");
        row.split(',').nth(10).expect("an AccuracyMeters column").to_owned()
    };
    assert_eq!(accuracy("AA:AA:AA:AA:AA:AA"), "6.6");
    assert_eq!(accuracy("CC:CC:CC:CC:CC:CC"), "2.65");
}

#[test]
fn wigle_csv_writes_coordinates_to_seven_decimals_when_fix_from_nmea_minutes() {
    // A stored fix from the 2026-10-07 drive: degrees plus minutes over sixty, as the parser
    // computes them, with more digits than the receiver resolves.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![observation(
            SLOT,
            [0xAA; 6],
            -60,
            EPOCH_MS,
            fixed(45.02772083333333, -93.80174716666667),
        )],
    );

    let (csv, _) = export(&conn);
    let row = csv.lines().find(|line| line.starts_with("AA:AA:AA:AA:AA:AA")).expect("a row");
    // `CurrentLatitude` and `CurrentLongitude` are the eighth and ninth columns; no field before
    // them holds a comma here.
    let columns: Vec<&str> = row.split(',').collect();
    assert_eq!((columns[7], columns[8]), ("45.0277208", "-93.8017472"), "{row}");
}

#[test]
fn wigle_csv_strips_padding_when_stored_ssid_cloaked() {
    // What a node flashed before `beacon::visible_ssid` existed put in the file: the
    // name's real length, every byte zero.
    let dir = tempfile::tempdir().expect("temp dir");
    let mut cloaked = observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut cloaked else { unreachable!() };
    obs.ssid = vec![0u8; 8];
    let conn = write(&dir, vec![cloaked]);

    let (csv, _) = export(&conn);
    let row = csv.lines().nth(2).expect("a row");
    assert!(row.contains("AA:AA:AA:AA:AA:AA,,["), "a cloaked SSID exports as hidden: {row:?}");
    assert!(!csv.contains('\0'), "no NUL may reach the file: {csv:?}");
}

#[test]
fn store_writes_auth_mode_token_when_security_named_or_unknown() {
    let cases = [
        (Security::Wpa2Psk, "[WPA2_PSK]"),
        (Security::Ble, "[BLE]"),
        // A discriminant this build does not name still says which value it was.
        (Security::Unknown(200), "[UNKNOWN:200]"),
    ];
    let records = cases.map(|(security, _)| {
        let mut record = observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0));
        let Record::Observation(obs) = &mut record else { unreachable!() };
        obs.security = security;
        record
    });
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, records.to_vec());

    let mut rows = conn.prepare("SELECT security FROM observation ORDER BY rowid").expect("query");
    let stored: Vec<String> = rows
        .query_map([], |row| row.get(0))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("text in every row");
    assert_eq!(stored, cases.map(|(_, text)| text));
}

#[test]
fn wigle_csv_writes_blank_frequency_when_sighting_ble() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut ble = observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut ble else { unreachable!() };
    obs.kind = RecordKind::Ble;
    obs.channel = 0;
    obs.ssid = Vec::new();
    obs.security = Security::Ble;
    let conn = write(&dir, vec![ble]);

    let (csv, _) = export(&conn);
    let row = csv.lines().nth(2).expect("a row");
    assert!(row.ends_with(",,,BLE"), "{row}");
    assert!(row.contains("AA:AA:AA:AA:AA:AA,,[BLE],"), "an empty SSID stays empty: {row}");
    // Channel 0 with a blank frequency behind it: a passive scan has no
    // "device type" code to put there, and the row says so by leaving it out.
    assert!(row.contains(",0,,-60,"), "channel 0, then no frequency: {row}");
}

/// The OpenRoaming triple, the widest roaming consortium element anybody real
/// beacons.
const OPEN_ROAMING: [u8; 17] = [
    0x02, 0x55, //
    0x5A, 0x03, 0xBA, 0x00, 0x00, //
    0xBA, 0xA2, 0xD0, 0x00, 0x00, //
    0xBA, 0xA2, 0xD0, 0x20, 0x00,
];

#[test]
fn wigle_csv_writes_rcois_when_access_point_is_passpoint() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut passpoint = observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut passpoint else { unreachable!() };
    obs.rcoi = Some(OPEN_ROAMING.to_vec());
    let conn = write(&dir, vec![passpoint]);

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    assert!(
        csv.contains("5A03BA0000 BAA2D00000 BAA2D02000,,WIFI"),
        "the identifiers in WiGLE's spelling, and no manufacturer id: {csv}"
    );
}

#[test]
fn wigle_csv_keeps_rcois_when_strongest_lacks_them() {
    // A beacon without the element outshouts a weaker one with it. The row's
    // position and signal are the strong sighting's; its identifiers are the
    // window's.
    let dir = tempfile::tempdir().expect("temp dir");
    let mut weak = observation(SLOT, [0xAA; 6], -80, EPOCH_MS, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut weak else { unreachable!() };
    obs.rcoi = Some(OPEN_ROAMING.to_vec());
    let strong = observation(OTHER_SLOT, [0xAA; 6], -40, EPOCH_MS + 1000, fixed(38.0, -123.0));
    let conn = write(&dir, vec![weak, strong]);

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    let row = csv.lines().nth(2).expect("a row");
    assert!(row.contains(",-40,38,-123,"), "the strong sighting submits: {row}");
    assert!(
        row.ends_with("5A03BA0000 BAA2D00000 BAA2D02000,,WIFI"),
        "and the weak one's identifiers ride along: {row}"
    );
}

/// A sighting of `[0xAA; 6]` with `rssi` and `ssid`, otherwise as [`observation`].
fn hidden_ap(rssi: i16, at_ms: i64, fix: Fix, ssid: &[u8]) -> Record {
    let mut record = observation(SLOT, [0xAA; 6], rssi, at_ms, fix);
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.ssid = ssid.to_vec();
    record
}

#[test]
fn wigle_csv_names_row_when_weaker_later_sighting_carries_name() {
    // A hidden AP's beacon, blank and strong, then a weak probe response that
    // names it. The held winner takes the loser's name.
    let dir = tempfile::tempdir().expect("temp dir");
    let strong = hidden_ap(-40, EPOCH_MS, fixed(38.0, -123.0), b"");
    let weak = hidden_ap(-80, EPOCH_MS + 1000, fixed(37.0, -122.0), b"Hidden Home");
    let conn = write(&dir, vec![strong, weak]);

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    let row = csv.lines().nth(2).expect("a row");
    assert!(row.contains(",-40,38,-123,"), "the strong sighting submits: {row}");
    assert_eq!(row.split(',').nth(1), Some("Hidden Home"), "{row}");
}

#[test]
fn wigle_csv_names_row_when_stronger_later_sighting_is_blank() {
    // The other path through the fold: the named sighting is held when the
    // stronger blank one arrives and wins.
    let dir = tempfile::tempdir().expect("temp dir");
    let weak = hidden_ap(-80, EPOCH_MS, fixed(37.0, -122.0), b"Hidden Home");
    let strong = hidden_ap(-40, EPOCH_MS + 1000, fixed(38.0, -123.0), b"");
    let conn = write(&dir, vec![weak, strong]);

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    let row = csv.lines().nth(2).expect("a row");
    assert!(row.contains(",-40,38,-123,"), "the strong sighting submits: {row}");
    assert_eq!(row.split(',').nth(1), Some("Hidden Home"), "{row}");
}

#[test]
fn wigle_csv_names_row_when_strongest_sighting_is_cloaked_with_padding() {
    // A cloaked beacon's NUL padding is as blank as an empty name.
    let dir = tempfile::tempdir().expect("temp dir");
    let strong = hidden_ap(-40, EPOCH_MS, fixed(38.0, -123.0), &[0; 6]);
    let weak = hidden_ap(-80, EPOCH_MS + 1000, fixed(37.0, -122.0), b"Hidden Home");
    let conn = write(&dir, vec![strong, weak]);

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    let row = csv.lines().nth(2).expect("a row");
    assert_eq!(row.split(',').nth(1), Some("Hidden Home"), "{row}");
}

#[test]
fn wigle_csv_keeps_winner_ssid_when_loser_names_another() {
    // A winner with a name keeps it.
    let dir = tempfile::tempdir().expect("temp dir");
    let strong = hidden_ap(-40, EPOCH_MS, fixed(38.0, -123.0), b"Front Door");
    let weak = hidden_ap(-80, EPOCH_MS + 1000, fixed(37.0, -122.0), b"Back Door");
    let conn = write(&dir, vec![strong, weak]);

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    let row = csv.lines().nth(2).expect("a row");
    assert_eq!(row.split(',').nth(1), Some("Front Door"), "{row}");
}

#[test]
fn wigle_csv_leaves_ssid_blank_when_name_heard_only_in_another_window() {
    // Past the default recapture width, so two windows. Each row reports what
    // its own window heard.
    let dir = tempfile::tempdir().expect("temp dir");
    let blank = hidden_ap(-40, EPOCH_MS, fixed(38.0, -123.0), b"");
    let later = hidden_ap(-80, EPOCH_MS + 3_600_001, fixed(37.0, -122.0), b"Hidden Home");
    let conn = write(&dir, vec![blank, later]);

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 2);
    let first = csv.lines().nth(2).expect("a first row");
    let second = csv.lines().nth(3).expect("a second row");
    assert_eq!(first.split(',').nth(1), Some(""), "{first}");
    assert_eq!(second.split(',').nth(1), Some("Hidden Home"), "{second}");
}

#[test]
fn wigle_csv_leaves_ssid_blank_when_only_name_heard_is_excluded() {
    // The excluded sighting never reaches the fold, so it cannot lend.
    let dir = tempfile::tempdir().expect("temp dir");
    let strong = hidden_ap(-40, EPOCH_MS, fixed(38.0, -123.0), b"");
    let weak = hidden_ap(-80, EPOCH_MS + 1000, fixed(37.0, -122.0), b"Hidden Home");
    let conn = write(&dir, vec![strong, weak]);

    let filter = ExportFilter {
        excluded_ssids: HashSet::from([b"Hidden Home".to_vec()]),
        ..Default::default()
    };
    let (csv, summary) = export_with(&conn, &filter);
    assert_eq!(summary.rows, 1);
    assert_eq!(summary.excluded_ssid, 1);
    let row = csv.lines().nth(2).expect("a row");
    assert_eq!(row.split(',').nth(1), Some(""), "{row}");
    assert!(!csv.contains("Hidden Home"), "{csv}");
}

#[test]
fn wigle_csv_keeps_mfgr_id_when_only_weaker_later_sighting_carries_it() {
    // The other order: the best sighting is already held when a weaker
    // advertisement with the manufacturer data arrives.
    let dir = tempfile::tempdir().expect("temp dir");
    let ble = |slot, rssi, at_ms, mfgr_id| {
        let mut record = observation(slot, [0xAA; 6], rssi, at_ms, fixed(37.0, -122.0));
        let Record::Observation(obs) = &mut record else { unreachable!() };
        obs.kind = RecordKind::Ble;
        obs.channel = 0;
        obs.ssid = Vec::new();
        obs.security = Security::Ble;
        obs.mfgr_id = mfgr_id;
        record
    };
    let conn = write(
        &dir,
        vec![ble(SLOT, -40, EPOCH_MS, None), ble(OTHER_SLOT, -80, EPOCH_MS + 1000, Some(76))],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    assert!(csv.contains(",0,,-40,37,-122,16,0,,76,BLE"), "{csv}");
}

#[test]
fn wigle_csv_writes_mfgr_id_when_ble_advertiser_carries_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut ble = observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut ble else { unreachable!() };
    obs.kind = RecordKind::Ble;
    obs.channel = 0;
    obs.ssid = Vec::new();
    obs.security = Security::Ble;
    obs.mfgr_id = Some(76);
    let conn = write(&dir, vec![ble]);

    let (csv, _) = export(&conn);
    assert!(
        csv.contains(",0,,-60,37,-122,16,0,,76,BLE"),
        "no frequency and no consortium, and the identifier as a number: {csv}"
    );
}

#[test]
fn wigle_csv_writes_ble_name_in_ssid_column_when_advertiser_sent_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut ble =
        as_ble(observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)), Some(76));
    let Record::Observation(obs) = &mut ble else { unreachable!() };
    obs.ssid = b"Kitchen, left".to_vec();
    let conn = write(&dir, vec![ble]);

    let (csv, _) = export(&conn);
    let row = csv.lines().nth(2).expect("a row");
    assert!(
        row.starts_with("AA:AA:AA:AA:AA:AA,\"Kitchen, left\",[BLE],"),
        "quoted as any SSID: {row}"
    );
    assert!(row.ends_with(",76,BLE"), "{row}");
}

/// `record` as a BLE advertisement: no channel, no SSID, and the `[BLE]` security tag.
fn as_ble(mut record: Record, mfgr_id: Option<u16>) -> Record {
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.kind = RecordKind::Ble;
    obs.channel = 0;
    obs.ssid = Vec::new();
    obs.security = Security::Ble;
    obs.mfgr_id = mfgr_id;
    record
}

#[test]
fn wigle_csv_writes_row_per_kind_when_address_is_both() {
    // One address can be a Wi-Fi network and a BLE advertiser at once; WiGLE
    // records each, so neither may win the other's window.
    let dir = tempfile::tempdir().expect("temp dir");
    let wifi = observation(SLOT, [0xAA; 6], -50, EPOCH_MS, fixed(37.0, -122.0));
    let ble = as_ble(observation(SLOT, [0xAA; 6], -70, EPOCH_MS + 3000, fixed(37.0, -122.0)), None);
    let conn = write(&dir, vec![wifi, ble]);

    let (csv, summary) = export(&conn);
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    assert_eq!(summary.rows, 2);
    assert_eq!(rows.len(), 2, "{csv}");
    assert!(rows.iter().any(|row| row.ends_with(",WIFI")), "{csv}");
    assert!(rows.iter().any(|row| row.ends_with(",BLE")), "{csv}");
}

#[test]
fn wigle_csv_keeps_identifiers_within_kind_when_address_is_both() {
    let dir = tempfile::tempdir().expect("temp dir");
    let wifi = observation(SLOT, [0xAA; 6], -50, EPOCH_MS, fixed(37.0, -122.0));
    let ble =
        as_ble(observation(SLOT, [0xAA; 6], -70, EPOCH_MS + 3000, fixed(37.0, -122.0)), Some(76));
    let conn = write(&dir, vec![wifi, ble]);

    let (csv, _) = export(&conn);
    let row = |kind: &str| {
        csv.lines().find(|row| row.ends_with(kind)).unwrap_or_else(|| panic!("{kind}: {csv}"))
    };
    assert!(row(",WIFI").ends_with(",,,WIFI"), "no BLE identifier on the Wi-Fi row: {csv}");
    assert!(row(",BLE").ends_with(",,76,BLE"), "the BLE row keeps its own: {csv}");
}

#[test]
fn store_drops_without_blocking_when_queue_full() {
    // A stalled engine misses everything, including an assignment racing a node's
    // window. One lost observation is the cheaper failure, but must be visible.
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = StoreConfig::new(dir.path().join("wartui.db"));
    config.queue_depth = 1;
    config.batch_rows = 1024;
    config.batch_interval = Duration::from_secs(3600);
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");

    let flood: Vec<Record> =
        (0..2048).map(|n| observation(SLOT, [n as u8; 6], -60, EPOCH_MS, Fix::none())).collect();
    let dropped = store.submit(flood);

    assert!(dropped > 0, "a depth-1 queue and no draining should overflow");
    let stats = store.stats();
    assert_eq!(stats.dropped, dropped as u64, "and say so in the stats");
    assert_eq!((stats.failed, stats.failure), (0, None), "no write failed");
    assert_eq!(stats.lost(), dropped as u64);
}

/// A store of small batches whose writer may grow the database no further than `max_pages`.
fn capped(path: &std::path::Path, max_pages: u32) -> Store {
    let mut config = StoreConfig::new(path);
    config.batch_rows = 8;
    config.batch_interval = Duration::from_millis(10);
    config.max_pages = Some(max_pages);
    Store::create(&config, &CaptureInfo::default(), EPOCH_MS).expect("creating the store")
}

/// Sightings past what [`capped`]'s 64 pages hold, each with a 1 KiB body.
fn overfill() -> Vec<Record> {
    (0..512)
        .map(|n| {
            let mut record = observation(SLOT, [n as u8; 6], -60, EPOCH_MS, Fix::none());
            let Record::Observation(obs) = &mut record else { unreachable!() };
            obs.raw_body = Some(vec![0xA5; 1024]);
            record
        })
        .collect()
}

/// Make every `raw_frame` insert into the capture at `path` fail, for a reason that is not room.
fn refuse_raw_frames(path: &std::path::Path) {
    let conn = open_readwrite(path).expect("a second connection");
    conn.execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON raw_frame
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .expect("the trigger");
}

fn raw_frame() -> Record {
    Record::Raw(RawFrame { rx_at_ms: EPOCH_MS, slot: SLOT, kind: 1, bytes: vec![1, 2, 3] })
}

/// The capture's end time, and the counts of lost rows it records, by key in key order.
fn closed_out(path: &std::path::Path) -> (Option<i64>, Vec<(String, String)>) {
    let conn = open_readonly(path).expect("reopening read-only");
    let ended = conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("a row");
    let lost = conn
        .prepare("SELECT k, v FROM kv WHERE k LIKE 'capture.rows%' ORDER BY k")
        .expect("kv query")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("kv rows")
        .collect::<Result<_, _>>()
        .expect("text");
    (ended, lost)
}

/// The counts [`closed_out`] reads from a capture that lost `dropped` rows to its queue and
/// `failed` to failed writes.
fn lost_keys(dropped: u64, failed: u64) -> Vec<(String, String)> {
    vec![
        ("capture.rows_queue_dropped".to_owned(), dropped.to_string()),
        ("capture.rows_write_failed".to_owned(), failed.to_string()),
    ]
}

#[test]
fn store_counts_failed_rows_as_full_and_closes_out_when_database_cannot_grow() {
    // The page cap makes SQLite answer SQLITE_FULL, as a full disk does.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = capped(&path, 64);
    assert_eq!(store.submit(overfill()), 0, "the queue holds them all");
    wait_for("a batch to fail", || store.stats().failed > 0);
    assert_eq!(store.stats().failure, Some(WriteFailure::Full), "named while it runs");

    let report = store.close();
    assert_eq!(report.failure, Some(WriteFailure::Full));
    assert_eq!(report.dropped, 0);
    assert!(report.written > 0, "what fitted before the cap is kept: {report:?}");
    assert_eq!(report.written + report.failed, 512, "{report:?}");
    assert_eq!(report.lost(), report.failed);

    let (ended, lost) = closed_out(&path);
    assert!(ended.is_some(), "an update of the capture row adds no page, so the cap lets it by");
    assert_eq!(lost, lost_keys(0, report.failed), "the queue's count is there at 0");
    let conn = open_readonly(&path).expect("reopening read-only");
    let kept: i64 =
        conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).expect("a count");
    assert_eq!(kept as u64, report.written, "a failed batch leaves no row behind");
}

#[test]
fn store_types_failure_as_other_when_write_fails_with_room_left() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = store(&dir);
    refuse_raw_frames(&path);
    assert_eq!(store.submit(vec![raw_frame()]), 0);
    let report = store.close();
    assert_eq!((report.failed, report.failure), (1, Some(WriteFailure::Other)));
    assert_eq!(report.dropped, 0);
    assert_eq!(closed_out(&path).1, lost_keys(0, 1));
}

#[test]
fn store_records_both_losses_when_queue_overflowed_and_a_write_failed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = store(&dir);
    refuse_raw_frames(&path);
    store.count_dropped(500);
    assert_eq!(store.submit(vec![raw_frame()]), 0);
    assert_eq!(store.close().lost(), 501);
    assert_eq!(closed_out(&path).1, lost_keys(500, 1));
}

#[test]
fn store_omits_lost_row_keys_when_only_the_queue_overflowed() {
    // The last host row saved, and it has the count.
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(&dir);
    store.count_dropped(500);
    assert_eq!(store.close().lost(), 500);
    let (ended, lost) = closed_out(&dir.path().join("wartui.db"));
    assert!(ended.is_some());
    assert_eq!(lost, []);
}

#[test]
fn store_records_why_capture_ended_when_it_ended_itself() {
    let reasons = [
        (Some(StopReason::LowSpace { free: 7 }), Some("low_space"), Some(EndedBy::LowSpace)),
        (Some(StopReason::DiskFull), Some("disk_full"), Some(EndedBy::DiskFull)),
        // Somebody else ended it, so the file keeps no key.
        (None, None, None),
    ];
    for (reason, token, read) in reasons {
        let dir = tempfile::tempdir().expect("temp dir");
        store(&dir).close_for(reason);
        let conn = open_readonly(&dir.path().join("wartui.db")).expect("reopening read-only");
        let stored: Option<String> = conn
            .query_row("SELECT v FROM kv WHERE k = 'capture.ended_by'", [], |r| r.get(0))
            .optional()
            .expect("kv query");
        assert_eq!(stored.as_deref(), token);
        assert_eq!(ended_by(&conn).expect("the reason"), read);
        assert!(closed_out(&dir.path().join("wartui.db")).0.is_some(), "beside its end time");
    }
}

#[test]
fn store_keeps_full_when_later_write_fails_otherwise() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = capped(&path, 64);
    // Made while there is room, and met only once there is none.
    refuse_raw_frames(&path);
    assert_eq!(store.submit(overfill()), 0);
    let settled = || {
        let stats = store.stats();
        stats.written + stats.failed == 512
    };
    wait_for("every sighting to be written or lost", settled);
    let full = store.stats();
    assert_eq!(full.failure, Some(WriteFailure::Full));

    assert_eq!(store.submit(vec![raw_frame()]), 0);
    wait_for("the refused frame", || store.stats().failed == full.failed + 1);
    assert_eq!(store.close().failure, Some(WriteFailure::Full), "it names the fix");
}

#[test]
fn store_omits_lost_row_keys_when_every_write_lands() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(&dir);
    assert_eq!(store.submit(vec![raw_frame()]), 0);
    assert_eq!(store.close().lost(), 0);
    let (ended, lost) = closed_out(&dir.path().join("wartui.db"));
    assert!(ended.is_some());
    assert_eq!(lost, []);
}

#[test]
fn store_reports_and_resets_peaks_when_taken() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(&dir);
    assert_eq!(store.take_peaks(), StorePeaks::default(), "nothing queued or written yet");

    let flood: Vec<Record> =
        (0..512).map(|n| observation(SLOT, [n as u8; 6], -60, EPOCH_MS, Fix::none())).collect();
    assert_eq!(store.submit(flood), 0);
    wait_for("every row to be written", || store.stats().written == 512);

    // The writer drains as the records go in, so how deep the queue got depends on the
    // machine; it held at least one record and never more than were sent.
    let peaks = store.take_peaks();
    assert!((1..=512).contains(&peaks.queue), "{peaks:?}");
    assert!(peaks.commit_us > 0, "a batch was written: {peaks:?}");
    assert_eq!(store.take_peaks(), StorePeaks::default(), "taking them starts again from 0");
    store.close();
}

#[test]
fn store_reports_batch_timings_on_close_when_asked() {
    // The benchmark divides rows by these, so a batch counted twice or not at all
    // would show up as a store that got better or worse for no reason.
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = StoreConfig::new(dir.path().join("wartui.db"));
    config.batch_rows = 8;
    config.batch_interval = Duration::from_secs(3600);
    config.timings = true;
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");

    let rows: Vec<Record> = (0..20u8)
        .map(|n| observation(SLOT, [0x02, 0, 0, 0, 0, n], -60, EPOCH_MS, Fix::none()))
        .collect();
    assert_eq!(store.submit(rows), 0);
    let report = store.close();

    assert_eq!(report.written, 20);
    assert_eq!(report.lost(), 0);
    // Two full batches of eight, then the four left over at close.
    let rows: Vec<usize> = report.batches.iter().map(|b| b.rows).collect();
    assert_eq!(rows, [8, 8, 4], "{report:?}");
    for batch in &report.batches {
        assert!(batch.commit <= batch.batch, "a commit is part of its batch: {report:?}");
    }
    assert!(
        report.batches.windows(2).all(|w| w[0].committed_at <= w[1].committed_at),
        "in the order they committed, so a warm-up can be cut off the front: {report:?}"
    );
}

#[test]
fn store_omits_batch_timings_when_not_asked() {
    // The list grows per commit for as long as a capture runs.
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(&dir);
    assert_eq!(store.submit(vec![observation(SLOT, [0xAA; 6], -60, EPOCH_MS, Fix::none())]), 0);
    let report = store.close();
    assert_eq!(report.written, 1);
    assert!(report.batches.is_empty());
}

#[test]
fn store_copies_and_truncates_wal_when_checkpoint_background() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let mut config = StoreConfig::new(&path);
    config.batch_rows = 8;
    config.batch_interval = Duration::from_millis(5);
    // Any WAL at all is past the limit, so every pass that catches up is followed by a
    // truncation, and the last one, with the writer gone, always catches up.
    config.checkpoint = Checkpoint::Background { every: Duration::ZERO, truncate_at: 0 };
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");

    for n in 0..20u8 {
        let rows: Vec<Record> = (0..10u8)
            .map(|m| observation(SLOT, [0x02, 0, 0, 0, n, m], -60, EPOCH_MS, Fix::none()))
            .collect();
        assert_eq!(store.submit(rows), 0);
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(50));
    let report = store.close();

    assert!(!report.checkpoints.passes.is_empty(), "{report:?}");
    assert!(!report.checkpoints.truncations.is_empty(), "{report:?}");
    let conn = open_readonly(&path).expect("reopening read-only");
    let rows: i64 =
        conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).expect("counting");
    assert_eq!(rows, 200, "copying the WAL back from another connection loses nothing");
}

#[test]
fn store_counts_caught_up_passes_when_checkpoint_background() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = StoreConfig::new(dir.path().join("wartui.db"));
    config.batch_rows = 10;
    // The row count is the only thing allowed to decide a commit: the writer also
    // flushes once `batch_interval` has passed since the last one, so a drain that
    // outruns a short interval splits one submit into two commits, two wake-ups and two
    // passes — and then a pass covering the first half satisfies a wait meant for the
    // second. An interval no drain reaches leaves one submit worth exactly one commit,
    // which `timings` lets this test insist on rather than assume.
    config.batch_interval = Duration::from_secs(60);
    config.timings = true;
    config.checkpoint = Checkpoint::Background { every: Duration::ZERO, truncate_at: u64::MAX };
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");

    assert_eq!(store.checkpoints_caught_up(), 0, "nothing has been committed yet");
    for n in 0..3u64 {
        let caught_up = store.checkpoints_caught_up();
        let rows: Vec<Record> = (0..10u8)
            .map(|m| observation(SLOT, [0x02, 0, 0, 2, n as u8, m], -60, EPOCH_MS, Fix::none()))
            .collect();
        assert_eq!(store.submit(rows), 0);
        // Sampled before the submit, not after it: one commit means one pass, and that
        // pass can finish before a sample taken later reads the count, leaving a wait for
        // a further increment that no other commit is coming to provide.
        wait_for("a checkpoint to catch up", || store.checkpoints_caught_up() > caught_up);
    }
    let report = store.close();
    assert_eq!(report.batches.len(), 3, "one commit per submit");
}

#[test]
fn store_counts_no_caught_up_passes_when_checkpoint_inline() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = StoreConfig::new(dir.path().join("wartui.db"));
    config.batch_rows = 10;
    config.batch_interval = Duration::from_secs(60);
    config.checkpoint = Checkpoint::Inline;
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");

    let rows: Vec<Record> = (0..10u8)
        .map(|m| observation(SLOT, [0x02, 0, 0, 3, 0, m], -60, EPOCH_MS, Fix::none()))
        .collect();
    assert_eq!(store.submit(rows), 0);
    wait_for("the batch to commit", || store.stats().written >= 10);
    // There is no checkpointer thread to count, and the commits do their own.
    assert_eq!(store.checkpoints_caught_up(), 0);
    store.close();
}

/// How far the WAL file grows past the schema's commit over twenty small commits, each settled
/// before the next, under `checkpoint`.
///
/// Past the schema's commit, because that commit is the WAL's first and largest: it sets the
/// file's high-water mark, which grows with every table the schema adds.
///
/// Settled means committed, and — where there is a checkpointer — checkpointed: what the
/// comparison below is about is what the WAL holds once a pass has had its turn, not how
/// much of one a given machine got through in a fixed wait.
fn wal_after_settled_commits(checkpoint: Checkpoint) -> u64 {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let mut config = StoreConfig::new(&path);
    config.batch_rows = 50;
    // The row count is the only thing allowed to decide a commit: the writer also
    // flushes once `batch_interval` has passed since the last one, so a drain that
    // outruns a short interval splits one submit into two commits, two wake-ups and two
    // passes — and then a pass covering the first half satisfies a wait meant for the
    // second. An interval no drain reaches leaves one submit worth exactly one commit,
    // which `timings` lets this test insist on rather than assume.
    config.batch_interval = Duration::from_secs(60);
    config.timings = true;
    // So that inline, SQLite's own checkpoint never rewinds the WAL either.
    config.wal_autocheckpoint_pages = Some(1_000_000);
    config.checkpoint = checkpoint;
    let checkpointed = matches!(checkpoint, Checkpoint::Background { .. });
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");
    let wal = dir.path().join("wartui.db-wal");
    let created = std::fs::metadata(&wal).map_or(0, |m| m.len());

    for n in 0..20u64 {
        let caught_up = store.checkpoints_caught_up();
        let rows: Vec<Record> = (0..50u8)
            .map(|m| observation(SLOT, [0x02, 0, 0, 1, n as u8, m], -60, EPOCH_MS, Fix::none()))
            .collect();
        assert_eq!(store.submit(rows), 0);
        wait_for("the batch to commit", || store.stats().written >= (n + 1) * 50);
        if checkpointed {
            wait_for("a checkpoint to catch up", || store.checkpoints_caught_up() > caught_up);
        }
    }
    let size = std::fs::metadata(&wal).map_or(0, |m| m.len());
    let report = store.close();
    // What the waiting above rests on, checked rather than described: a submit the writer
    // split in two would put a commit's frames in the WAL that no pass was waited for.
    assert_eq!(report.batches.len(), 20, "one commit per submit");
    size.saturating_sub(created)
}

#[test]
fn store_keeps_wal_one_commit_long_when_checkpoint_background() {
    let inline = wal_after_settled_commits(Checkpoint::Inline);
    // Never truncated, so a small WAL can only be the writer rewinding it.
    let background = wal_after_settled_commits(Checkpoint::Background {
        every: Duration::ZERO,
        truncate_at: u64::MAX,
    });
    // Never checkpointed, the WAL holds all twenty commits past the schema's — 70 frames of
    // them. Rewound, the file stays within a frame of the schema's commit, its high-water mark,
    // since rewinding reuses the frames rather than shortening the file. Every pass has caught
    // up before the next commit is sent, so the gap that leaves is settled rather than raced
    // for: the margin here is slack, not the thing under test.
    assert!(background * 4 < inline, "background {background} bytes, inline {inline}");
}

#[test]
fn store_background_checkpoint_runs_owed_pass_when_fleet_quiet() {
    // The writer's own checkpoint is off, so a wake-up the checkpointer passes over would
    // leave that commit unsynced until the next commit, which a quiet fleet never sends.
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = StoreConfig::new(dir.path().join("wartui.db"));
    config.batch_interval = Duration::from_millis(10);
    config.checkpoint =
        Checkpoint::Background { every: Duration::from_millis(200), truncate_at: u64::MAX };
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");

    // Two commits well inside one interval, then nothing.
    assert_eq!(store.submit(vec![observation(SLOT, [0xAA; 6], -60, EPOCH_MS, Fix::none())]), 0);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(store.submit(vec![observation(SLOT, [0xBB; 6], -60, EPOCH_MS, Fix::none())]), 0);
    // Waits rather than sleeps: a pass's fsync can stall for hundreds of milliseconds on a
    // loaded disk, so a fixed sleep races it. The first commit's pass counts one, and only the
    // owed pass makes two, so a passed-over wake-up still fails here.
    wait_for("the second commit's pass", || store.checkpoints_caught_up() >= 2);

    let closing = std::time::Instant::now();
    let report = store.close();
    let before_close = report.checkpoints.passes.iter().filter(|p| p.finished_at < closing).count();
    assert!(
        before_close >= 2,
        "the second commit's pass runs when the interval is up, not at close: {report:?}"
    );
}

#[test]
fn store_defaults_to_background_checkpoint_when_config_new() {
    // What the card measured best: see `StoreConfig::new`.
    let config = StoreConfig::new("unused.db");
    assert_eq!(
        config.checkpoint,
        Checkpoint::Background { every: Duration::ZERO, truncate_at: 64 << 20 }
    );
    assert_eq!(
        (config.batch_interval, config.batch_rows, config.queue_depth),
        (Duration::from_secs(1), 16_384, 16_384)
    );

    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(&dir);
    assert_eq!(store.submit(vec![observation(SLOT, [0xAA; 6], -60, EPOCH_MS, Fix::none())]), 0);
    let report = store.close();
    assert!(!report.checkpoints.passes.is_empty(), "{report:?}");
}

#[test]
fn store_reports_no_passes_on_close_when_checkpoint_inline() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = StoreConfig::new(dir.path().join("wartui.db"));
    config.batch_interval = Duration::from_millis(10);
    config.checkpoint = Checkpoint::Inline;
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");
    assert_eq!(store.submit(vec![observation(SLOT, [0xAA; 6], -60, EPOCH_MS, Fix::none())]), 0);
    let report = store.close();
    assert!(report.checkpoints.passes.is_empty() && report.checkpoints.truncations.is_empty());
}

fn has_bssid_index(path: &std::path::Path) -> bool {
    open_readonly(path)
        .expect("reopening read-only")
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'obs_bssid'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .expect("asking for the index")
        == 1
}

#[test]
fn store_exports_every_network_when_bssid_unindexed() {
    // The index cost the card fourteen times the writes and made export slower; the
    // export's scan and sort must still find every network without it.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -70, EPOCH_MS, fixed(37.0, -122.0)),
            observation(OTHER_SLOT, [0xAA; 6], -50, EPOCH_MS + 1_000, fixed(37.1, -122.1)),
            observation(SLOT, [0xBA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
        ],
    );
    assert!(!has_bssid_index(&dir.path().join("wartui.db")));

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 2, "{csv}");
    assert!(csv.contains(",-50,37.1,"), "still the strongest sighting: {csv}");
}

#[test]
fn store_uses_page_size_when_creating_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let mut config = StoreConfig::new(&path);
    config.page_size = Some(16_384);
    config.cache_kib = Some(32 * 1024);
    config.wal_autocheckpoint_pages = Some(4000);
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    Store::create(&config, &info, EPOCH_MS).expect("creating the store").close();

    let conn = open_readonly(&path).expect("reopening read-only");
    let page_size: i64 =
        conn.pragma_query_value(None, "page_size", |r| r.get(0)).expect("reading page_size");
    assert_eq!(page_size, 16_384, "set before WAL wrote the header, or it would be 4096");
}

#[test]
fn wigle_csv_takes_first_seen_from_unpositioned_when_window_zero() {
    // A capture without --lat then a positioned one hours later is a normal way to
    // end up with both in one file. Pinned to the zero window, which folds a
    // network's whole capture into one row; the default window splits these
    // three hours apart and is covered below.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, Fix::none()),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS + 10_800_000, fixed(37.0, -122.0)),
        ],
    );

    let (csv, summary) =
        export_with(&conn, &ExportFilter { recapture_secs: Some(0), ..ExportFilter::default() });
    assert_eq!(summary.rows, 1);
    assert!(
        csv.lines().nth(2).expect("a row").contains("2026-05-01 13:34:37"),
        "the earliest sighting's time, not the earliest positioned one: {csv}"
    );
}

#[test]
fn wigle_csv_takes_first_seen_from_window_start_when_unpositioned() {
    // The default window splits these three hours apart, so the second window's
    // row says when *it* opened, and the first window — heard, never positioned —
    // is counted rather than written.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, Fix::none()),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS + 10_800_000, fixed(37.0, -122.0)),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1);
    assert_eq!(summary.unpositioned, 1, "the window with no fix is counted, not written");
    assert!(
        csv.lines().nth(2).expect("a row").contains("2026-05-01 16:34:37"),
        "the second window's first sighting, not the capture's: {csv}"
    );
}

#[test]
fn wigle_csv_opens_new_row_when_sighting_past_recapture_window() {
    // WDGWars skips a re-scan of the same AP within the hour from scoring, so
    // a sighting just past the hour after the window opened has to be a row
    // of its own — the first re-hearing the site will count.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -55, EPOCH_MS + 3_601_000, fixed(37.1, -122.1)),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 2, "an hour and a second apart is two captures");
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    assert!(rows[0].contains("2026-05-01 13:34:37"), "{}", rows[0]);
    assert!(rows[1].contains("2026-05-01 14:34:38"), "{}", rows[1]);
    assert!(rows[1].contains("37.1,-122.1"), "the re-hearing's position: {}", rows[1]);
}

#[test]
fn wigle_csv_keeps_sighting_in_window_when_exactly_one_hour_later() {
    // The site's cooldown is one hour per user and MAC — "re-scanning the
    // same AP within 1h is silently skipped from scoring; GPS may still be
    // refined" — and the window is that rule, inclusive at the boundary,
    // because a sighting opens the next window only past the width. So a
    // re-hearing exactly on the hour stays in the row already submitted, and
    // the stronger reading of the two is the one it carries: the GPS
    // refinement the rule allows.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -50, EPOCH_MS + 3_600_000, fixed(37.5, -122.5)),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 1, "an hour apart on the mark is one capture");
    let row = csv.lines().nth(2).expect("a row");
    assert!(row.contains("37.5,-122.5"), "the strongest of the two: {row}");
    assert!(row.contains("2026-05-01 13:34:37"), "and the window's own start: {row}");
}

#[test]
fn wigle_csv_orders_rows_by_window_start_when_stored_out_of_order() {
    // The fold visits networks in address order; the file must not.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(OTHER_SLOT, [0xBA; 6], -60, EPOCH_MS + 60_000, fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
        ],
    );

    let (csv, _) = export(&conn);
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    assert!(rows[0].starts_with("AA:AA:AA:AA:AA:AA,"), "{}", rows[0]);
    assert!(rows[1].starts_with("BA:BA:BA:BA:BA:BA,"), "{}", rows[1]);
}

#[test]
fn wigle_csv_interleaves_networks_by_window_start_when_windows_alternate() {
    // The fold finishes AA's windows before it reaches BA, so an order by network
    // would write AA, AA, BA. The file is ordered by window start.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xBA; 6], -60, EPOCH_MS + 1_800_000, fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS + 7_200_000, fixed(37.0, -122.0)),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 3, "{csv}");
    let macs: Vec<&str> = csv.lines().skip(2).map(|row| &row[..17]).collect();
    assert_eq!(macs, ["AA:AA:AA:AA:AA:AA", "BA:BA:BA:BA:BA:BA", "AA:AA:AA:AA:AA:AA"]);
}

/// No fold: a row per positioned sighting.
fn unfolded() -> ExportFilter {
    ExportFilter { recapture_secs: None, ..ExportFilter::default() }
}

#[test]
fn wigle_csv_writes_row_per_sighting_when_not_folded() {
    // Every observation helps place the network, so each row carries its own sighting's time,
    // signal and position, not the strongest's. The tallies still count one network.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -70, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -50, EPOCH_MS + 1_000, fixed(37.1, -122.1)),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS + 2_000, fixed(37.2, -122.2)),
            observation(SLOT, [0xBA; 6], -80, EPOCH_MS + 1_500, fixed(38.0, -123.0)),
        ],
    );

    let (csv, summary) = export_with(&conn, &unfolded());
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    let [first, second, other, third] = rows[..] else { panic!("{csv}") };
    for (row, mac, time, reading) in [
        (first, "AA:AA:AA:AA:AA:AA,", "13:34:37", ",-70,37,-122,"),
        (second, "AA:AA:AA:AA:AA:AA,", "13:34:38", ",-50,37.1,-122.1,"),
        (other, "BA:BA:BA:BA:BA:BA,", "13:34:38", ",-80,38,-123,"),
        (third, "AA:AA:AA:AA:AA:AA,", "13:34:39", ",-60,37.2,-122.2,"),
    ] {
        assert!(row.starts_with(mac) && row.contains(time) && row.contains(reading), "{row}");
    }
    assert_eq!((summary.rows, summary.unpositioned), (4, 0));
    assert_eq!(summary.wifi, KindStats { networks: 2, sightings: 4, rows: 4 });
}

#[test]
fn wigle_csv_keeps_stored_order_when_not_folded_and_heard_in_same_millisecond() {
    // Two nodes heard one network at once. Both are rows, and the order of the file is total.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(OTHER_SLOT, [0xAA; 6], -70, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -50, EPOCH_MS, fixed(37.1, -122.1)),
        ],
    );

    let (csv, summary) = export_with(&conn, &unfolded());
    assert_eq!(summary.rows, 2);
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    assert!(rows[0].contains(",-70,37,-122,"), "{csv}");
    assert!(rows[1].contains(",-50,37.1,-122.1,"), "{csv}");
}

#[test]
fn wigle_csv_counts_unpositioned_sighting_when_not_folded_beside_positioned_one() {
    // A fold lets the positioned sighting cover the other. Unfolded, nothing does.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -40, EPOCH_MS, Fix::none()),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS + 1_000, fixed(37.0, -122.0)),
        ],
    );

    let (csv, summary) = export_with(&conn, &unfolded());
    assert_eq!((summary.rows, summary.unpositioned, summary.sightings()), (1, 1, 2));
    let row = csv.lines().nth(2).expect("a row");
    assert!(row.contains("13:34:38"), "its own time, not the unpositioned one's: {row}");
}

#[test]
fn wigle_csv_leaves_ssid_blank_when_not_folded_beside_named_sighting() {
    // Each row reports what its own sighting heard, so a name crosses to no neighbor.
    let dir = tempfile::tempdir().expect("temp dir");
    let blank = hidden_ap(-40, EPOCH_MS, fixed(38.0, -123.0), b"");
    let named = hidden_ap(-80, EPOCH_MS + 1_000, fixed(37.0, -122.0), b"Hidden Home");
    let conn = write(&dir, vec![blank, named]);

    let (csv, _) = export_with(&conn, &unfolded());
    let ssids: Vec<&str> =
        csv.lines().skip(2).map(|row| row.split(',').nth(1).expect("an SSID")).collect();
    assert_eq!(ssids, ["", "Hidden Home"], "{csv}");
}

#[test]
fn wigle_csv_writes_identical_file_when_run_twice_on_one_connection() {
    // The sort goes through a temporary table on the caller's connection, which a
    // second export must start afresh rather than add to.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xBA; 6], -60, EPOCH_MS + 60_000, fixed(37.0, -122.0)),
        ],
    );

    let first = export(&conn);
    let second = export(&conn);
    assert_eq!(first.1.rows, 2);
    assert_eq!(first, second);
}

#[test]
fn store_refuses_database_when_schema_version_differs() {
    // Reading another shape's tables as this build's would export rows of the wrong
    // shape, or values that meant something else.
    //
    // 1 is the case that matters: captures stamped 1 span several shapes. 2 is the previous shape.
    for found in [99, 1, SCHEMA_VERSION - 1] {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("wartui.db");
        let other = Connection::open(&path).expect("creating");
        other.pragma_update(None, "user_version", found).expect("stamping");
        drop(other);

        let opened = open_readonly(&path);
        assert!(
            matches!(
                opened,
                Err(StoreError::SchemaMismatch { found: f, ours })
                    if f == found && ours == SCHEMA_VERSION
            ),
            "expected v{found} to be refused, got {opened:?}"
        );

        let still: i32 = Connection::open(&path)
            .expect("reopening")
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("reading the version");
        assert_eq!(still, found, "and the marker must be left alone");
    }
}

#[test]
fn store_refuses_capture_when_schema_version_is_12() {
    // 12 is the shape before sightings named a source. No migration brings one forward.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    create(&path);
    Connection::open(&path)
        .expect("opening")
        .pragma_update(None, "user_version", 12)
        .expect("stamping 12");

    for opened in [open_readonly(&path), open_readwrite(&path)] {
        assert!(
            matches!(
                opened,
                Err(StoreError::SchemaMismatch { found: 12, ours }) if ours == SCHEMA_VERSION
            ),
            "expected a capture stamped 12 to be refused, got {opened:?}"
        );
    }
}

/// Create a store at `path` and close it, leaving a stamped file behind.
fn create(path: &std::path::Path) {
    open_at(path).close();
}

#[test]
fn store_reopens_database_when_schema_version_matches() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    create(&path);
    open_readonly(&path).expect("reopening a file this build wrote");
}

#[test]
fn store_refuses_create_when_file_exists() {
    // A capture holds one run, so a second run into the same path is refused rather
    // than appended to, and the file it found is left exactly as it was.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    create(&path);
    let before = std::fs::read(&path).expect("reading the capture");

    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let created = Store::create(&StoreConfig::new(&path), &info, EPOCH_MS);
    assert!(
        matches!(&created, Err(StoreError::Exists(p)) if *p == path),
        "expected the existing file to be refused, got {created:?}"
    );
    drop(created);
    assert_eq!(std::fs::read(&path).expect("rereading the capture"), before);
}

#[test]
fn store_stamps_schema_version_when_creating_file() {
    // The stamp is what makes the next read-only open recognize the file as this
    // build's.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    open_at(&path).close();

    let conn = open_readonly(&path).expect("reopening");
    let version: i32 =
        conn.pragma_query_value(None, "user_version", |row| row.get(0)).expect("the version");
    assert_eq!(version, SCHEMA_VERSION);
}

#[test]
fn store_refuses_file_when_stamped_schema_version_has_no_capture_table() {
    for setup in ["", "CREATE TABLE unrelated (id INTEGER PRIMARY KEY);"] {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("other.db");
        let other = Connection::open(&path).expect("creating");
        other.execute_batch(setup).expect("creating the tables");
        other.pragma_update(None, "user_version", SCHEMA_VERSION).expect("stamping");
        drop(other);

        let reading = open_readonly(&path);
        assert!(matches!(reading, Err(StoreError::NotACapture)), "read-only: {reading:?}");
        let writing = open_readwrite(&path);
        assert!(matches!(writing, Err(StoreError::NotACapture)), "read-write: {writing:?}");
    }
}

/// `SCHEMA_VERSION`, then the SQL of every table, index, trigger and view, by type then name.
/// SQLite's own objects are left out. The version line is the store's; [`split_shape`] drops it, so
/// another database's test reads the body alone.
pub(crate) fn schema_shape(conn: &Connection) -> String {
    let objects: Vec<String> = conn
        .prepare(
            "SELECT sql FROM sqlite_master
             WHERE sql IS NOT NULL AND substr(name, 1, 7) != 'sqlite_'
             ORDER BY type, name",
        )
        .expect("preparing the object query")
        .query_map([], |row| row.get(0))
        .expect("listing objects")
        .collect::<Result<_, _>>()
        .expect("reading objects");

    let mut shape = format!("SCHEMA_VERSION {SCHEMA_VERSION}\n");
    for sql in objects {
        writeln!(shape, "\n{}", normalized_sql(&sql)).expect("writing to a string");
    }
    shape
}

/// `sql` without `--` comments and with whitespace collapsed, each column or constraint on its own
/// line. Whitespace inside a parenthesis or around a comma is dropped too, so only a space added or
/// removed just before `(` still shows.
///
/// It reads no string literals and no `/* */` comments, and `SCHEMA` has neither. A `--` inside a
/// literal would hide the rest of its line, and a `/* */` comment would show as a change.
fn normalized_sql(sql: &str) -> String {
    let code: Vec<&str> = sql.lines().map(|line| line.split("--").next().unwrap_or("")).collect();
    let collapsed = code.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");

    let mut text = String::new();
    let mut depth = 0;
    for c in collapsed.chars() {
        match c {
            ' ' if text.ends_with(['(', ' ']) => {}
            '(' => {
                depth += 1;
                text.push_str(if depth == 1 { "(\n  " } else { "(" });
            }
            ')' => {
                text.truncate(text.trim_end().len());
                text.push_str(if depth == 1 { "\n)" } else { ")" });
                depth -= 1;
            }
            ',' => {
                text.truncate(text.trim_end().len());
                text.push_str(if depth == 1 { ",\n  " } else { ", " });
            }
            c => text.push(c),
        }
    }
    text
}

/// What the shape test concludes. Each failure carries the version its replacement file is headed
/// with, chosen so that pasting the replacement never passes until the constant has moved.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum ShapeCheck {
    Pass,
    /// The SQL changed and the constant did not.
    ForgottenBump {
        replacement: i32,
    },
    /// The constant moved past the file, so the file needs updating.
    FileBehind {
        replacement: i32,
    },
    /// The file names a version the constant has not reached.
    ConstantBehind {
        replacement: i32,
    },
}

pub(crate) fn shape_check(
    constant: i32,
    body: &str,
    file_version: i32,
    file_body: &str,
) -> ShapeCheck {
    if constant < file_version {
        ShapeCheck::ConstantBehind { replacement: file_version }
    } else if constant > file_version {
        ShapeCheck::FileBehind { replacement: constant }
    } else if body != file_body {
        ShapeCheck::ForgottenBump { replacement: file_version + 1 }
    } else {
        ShapeCheck::Pass
    }
}

/// A shape's version line and the body after it.
pub(crate) fn split_shape(shape: &str) -> (i32, &str) {
    let (line, body) = shape.split_once('\n').expect("a shape has a version line");
    let version = line.strip_prefix("SCHEMA_VERSION ").expect("a shape starts with its version");
    (version.parse().expect("a shape's version is a number"), body)
}

/// The lines only `old` holds, marked `-`, and the lines only `new` holds, marked `+`.
fn line_diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // `common[i][j]` is the longest common subsequence of `old[i..]` and `new[j..]`.
    let mut common = vec![vec![0_usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i][j] = if old[i] == new[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }

    let mut diff = String::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            i += 1;
            j += 1;
        } else if j == new.len() || (i < old.len() && common[i + 1][j] >= common[i][j + 1]) {
            writeln!(diff, "- {}", old[i]).expect("writing to a string");
            i += 1;
        } else {
            writeln!(diff, "+ {}", new[j]).expect("writing to a string");
            j += 1;
        }
    }
    diff
}

/// The store's shape file and the source that holds its `SCHEMA_VERSION`.
const STORE_SHAPE: ShapeFile =
    ShapeFile { path: "tests/schema_shape.txt", source: "store/schema.rs" };

/// A shape file, and the source whose `SCHEMA_VERSION` it is checked against.
pub(crate) struct ShapeFile {
    pub(crate) path: &'static str,
    pub(crate) source: &'static str,
}

/// What to do about a failed check, the lines that differ, and the file to regenerate from. `None`
/// when the check passed.
pub(crate) fn shape_failure(
    check: ShapeCheck,
    constant: i32,
    body: &str,
    file: &str,
    names: &ShapeFile,
) -> Option<String> {
    let ShapeFile { path: file_name, source } = names;
    let (advice, replacement) = match check {
        ShapeCheck::Pass => return None,
        ShapeCheck::ForgottenBump { replacement } => (
            format!(
                "the schema differs from {file_name} and SCHEMA_VERSION is still {constant}: set \
                 SCHEMA_VERSION to {replacement} in {source}, and replace the file with the text \
                 below"
            ),
            replacement,
        ),
        ShapeCheck::FileBehind { replacement } => (
            format!(
                "SCHEMA_VERSION is {constant}, ahead of {file_name}: replace the file with the text \
                 below"
            ),
            replacement,
        ),
        ShapeCheck::ConstantBehind { replacement } => (
            format!(
                "SCHEMA_VERSION is {constant}, behind {file_name}: set SCHEMA_VERSION to {replacement} \
                 in {source}, and make the file match the text below"
            ),
            replacement,
        ),
    };
    let replacement = format!("SCHEMA_VERSION {replacement}\n{body}");
    let diff = line_diff(file, &replacement);
    let diff = if diff.is_empty() {
        "The file already matches the text below.\n".to_owned()
    } else {
        format!("Lines that differ from the file:\n{diff}")
    };
    Some(format!("{advice}\n\n{diff}\nReplacement file:\n{replacement}"))
}

#[test]
fn store_keeps_schema_shape_when_schema_version_unchanged() {
    // A bump relies on someone remembering it, so this catches the forgotten one. It reads the
    // live database, so a comment or whitespace change in `SCHEMA` passes.
    //
    // It cannot see a change in what a stored value means or a pragma. A hand edit of the file's
    // body that leaves its version line also passes: the file's diff is what a reviewer checks.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    create(&path);

    let shape = schema_shape(&open_readonly(&path).expect("reopening"));
    let (_, body) = split_shape(&shape);
    let file = include_str!("../schema_shape.txt");
    let (file_version, file_body) = split_shape(file);
    let check = shape_check(SCHEMA_VERSION, body, file_version, file_body);
    if let Some(failure) = shape_failure(check, SCHEMA_VERSION, body, file, &STORE_SHAPE) {
        panic!("{failure}");
    }
}

#[test]
fn shape_check_passes_when_body_and_version_match() {
    assert_eq!(shape_check(2, "a", 2, "a"), ShapeCheck::Pass);
}

#[test]
fn shape_check_reports_forgotten_bump_when_body_differs_and_version_equal() {
    assert_eq!(shape_check(2, "b", 2, "a"), ShapeCheck::ForgottenBump { replacement: 3 });
}

#[test]
fn shape_check_reports_file_behind_when_constant_ahead() {
    for body in ["a", "b"] {
        assert_eq!(shape_check(4, body, 2, "a"), ShapeCheck::FileBehind { replacement: 4 });
    }
}

#[test]
fn shape_check_reports_constant_behind_when_file_ahead() {
    for body in ["a", "b"] {
        assert_eq!(shape_check(2, body, 3, "a"), ShapeCheck::ConstantBehind { replacement: 3 });
    }
}

#[test]
fn shape_check_stays_red_when_replacement_pasted_without_bump() {
    let (constant, changed) = (2, "\nCREATE TABLE changed\n");
    let mut file = "SCHEMA_VERSION 2\n\nCREATE TABLE original\n".to_owned();

    // Each paste takes the replacement the last failure printed.
    for pastes in 0..3 {
        let (file_version, file_body) = split_shape(&file);
        let check = shape_check(constant, changed, file_version, file_body);
        assert_ne!(check, ShapeCheck::Pass, "after {pastes} pastes with no bump");
        let failure =
            shape_failure(check, constant, changed, &file, &STORE_SHAPE).expect("a failure");
        let (_, replacement) = failure.split_once("Replacement file:\n").expect("a replacement");
        assert!(replacement.starts_with("SCHEMA_VERSION 3\n"), "{replacement}");
        file = replacement.to_owned();
    }

    let (file_version, file_body) = split_shape(&file);
    assert_eq!(shape_check(3, changed, file_version, file_body), ShapeCheck::Pass);
}

#[test]
fn shape_failure_shows_only_differing_lines_when_one_line_changes() {
    let body = "\nkeep\nnew\nkeep too\n";
    let file = "SCHEMA_VERSION 2\n\nkeep\nold\nkeep too\n";
    let check = ShapeCheck::ForgottenBump { replacement: 3 };

    let failure = shape_failure(check, 2, body, file, &STORE_SHAPE).expect("a failure");
    assert!(failure.contains("set SCHEMA_VERSION to 3"), "{failure}");
    let diff = failure.split_once("differ from the file:\n").expect("a diff").1;
    let diff = diff.split_once("\nReplacement file:").expect("a replacement").0;
    assert_eq!(diff, "- SCHEMA_VERSION 2\n+ SCHEMA_VERSION 3\n- old\n+ new\n");
}

/// The body of the shape of a database made by `sql`.
fn shape_of(sql: &str) -> String {
    let conn = Connection::open_in_memory().expect("opening");
    conn.execute_batch(sql).expect("applying the schema");
    let shape = schema_shape(&conn);
    split_shape(&shape).1.to_owned()
}

const SHAPE_BASE: &str = "
    CREATE TABLE one (id INTEGER PRIMARY KEY CHECK (id = 1), name TEXT);
    CREATE TABLE two (one_id INTEGER REFERENCES one(id), name TEXT);";

#[test]
fn schema_shape_changes_when_constraint_or_object_changes() {
    let base = shape_of(SHAPE_BASE);
    let trigger = "CREATE TRIGGER t AFTER INSERT ON one BEGIN DELETE FROM two; END;";
    let cases = [
        ("no check", SHAPE_BASE.replace(" CHECK (id = 1)", "")),
        ("no references", SHAPE_BASE.replace(" REFERENCES one(id)", "")),
        ("default", SHAPE_BASE.replace("one_id INTEGER", "one_id INTEGER DEFAULT 1")),
        ("collate", SHAPE_BASE.replace("id = 1), name TEXT", "id = 1), name TEXT COLLATE NOCASE")),
        ("unique", SHAPE_BASE.replace("id = 1), name TEXT", "id = 1), name TEXT UNIQUE")),
        ("unique index", format!("{SHAPE_BASE} CREATE UNIQUE INDEX i ON two(name);")),
        ("partial index", format!("{SHAPE_BASE} CREATE INDEX i ON two(name) WHERE one_id > 0;")),
        ("trigger", format!("{SHAPE_BASE} {trigger}")),
        ("view", format!("{SHAPE_BASE} CREATE VIEW v AS SELECT name FROM one;")),
    ];
    for (name, sql) in cases {
        assert_ne!(shape_of(&sql), base, "{name}");
    }
}

#[test]
fn schema_shape_stays_same_when_comment_or_whitespace_changes() {
    let base = shape_of(SHAPE_BASE);
    let cases = [
        SHAPE_BASE.replace("(id INTEGER", "(\n  -- A comment, with (punctuation.\n  id   INTEGER"),
        SHAPE_BASE.replace("name TEXT);", "name TEXT -- The last column.\n);"),
        SHAPE_BASE.replace(", name", " ,\n\tname"),
    ];
    for sql in cases {
        assert_eq!(shape_of(&sql), base, "{sql}");
    }
}

#[test]
fn schema_shape_splits_columns_when_table_has_constraints() {
    assert_eq!(
        shape_of(SHAPE_BASE),
        "\nCREATE TABLE one (\n  id INTEGER PRIMARY KEY CHECK (id = 1),\n  name TEXT\n)\n\
         \nCREATE TABLE two (\n  one_id INTEGER REFERENCES one(id),\n  name TEXT\n)\n"
    );
}

#[test]
fn store_records_bridge_when_bridge_announces() {
    // A capture says which dongle produced it.
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![Record::Bridge(BridgeSeen {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
            fw_version: "0.1.0".to_owned(),
            node_board: NodeBoard::Carrier10,
        })],
    );

    let (mac, fw, board): (Vec<u8>, String, String) = conn
        .query_row("SELECT bridge_mac, bridge_fw, node_board FROM capture", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .expect("the capture row");
    assert_eq!(mac, vec![0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24]);
    assert_eq!(fw, "0.1.0");
    assert_eq!(board, "carrier-10");
}

// ---------------------------------------------------------------------------
// Phase 4: assignment
// ---------------------------------------------------------------------------

/// An `assignment` row as stored: rx_at, slot, epoch, channels, ble.
type ShareRow = (i64, String, u8, i64, bool);

fn share_rows(conn: &Connection) -> Vec<ShareRow> {
    conn.prepare("SELECT rx_at, slot, epoch, channels, ble FROM assignment ORDER BY id")
        .expect("preparing")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))
        .expect("querying")
        .map(|r| r.expect("row"))
        .collect()
}

#[test]
fn store_records_share_and_withdrawn_rows_when_shares_change() {
    let dir = tempfile::tempdir().expect("temp dir");
    let channels =
        wartui_proto::plan::ChannelSet::from_run(wartui_proto::plan::IndexRun::new(5, 5));
    let conn = write(
        &dir,
        vec![
            Record::Share(ShareChange {
                rx_at_ms: EPOCH_MS,
                slot: SLOT,
                epoch: 7,
                channels,
                ble: false,
            }),
            Record::Share(ShareChange::withdrawn(EPOCH_MS + 5, SLOT)),
        ],
    );
    let bits = i64::try_from(channels.bits()).expect("forty-two bits fit");
    assert_eq!(
        share_rows(&conn),
        vec![
            (EPOCH_MS, "A2".to_owned(), 7, bits, false),
            (EPOCH_MS + 5, "A2".to_owned(), 0, 0, false),
        ],
        "a withdrawn share is epoch 0 with no channels and no Bluetooth"
    );
}

#[test]
fn store_records_bluetooth_share_when_share_holds_no_channels() {
    let dir = tempfile::tempdir().expect("temp dir");
    let share = ShareChange {
        rx_at_ms: EPOCH_MS,
        slot: SLOT,
        epoch: 3,
        channels: wartui_proto::plan::ChannelSet::empty(),
        ble: true,
    };
    let conn = write(&dir, vec![Record::Share(share)]);
    assert_eq!(share_rows(&conn), vec![(EPOCH_MS, "A2".to_owned(), 3, 0, true)]);
}

#[test]
fn wigle_csv_counts_network_once_when_heard_repeatedly() {
    let dir = tempfile::tempdir().expect("temp dir");
    let at = |n: i64| EPOCH_MS + n * 1000;
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, at(0), fixed(37.0, -122.0)),
            observation(SLOT, [0xBA; 6], -60, at(1), fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -60, at(2), fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -60, at(3), fixed(37.0, -122.0)),
        ],
    );

    let (_, summary) = export(&conn);
    assert_eq!(summary.wifi.networks, 2);
    assert_eq!(summary.wifi.sightings, 4);
    assert_eq!(summary.wifi.rows, 2);
    assert_eq!((summary.first_rx, summary.last_rx), (Some(at(0)), Some(at(3))));
}

#[test]
fn wigle_csv_skips_invalid_wifi_addresses_when_capture_preserves_them() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0x02; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            ble_observation(OTHER_SLOT, [0xC3; 6], EPOCH_MS + 1000, fixed(37.0, -122.0)),
            observation(SLOT, [0; 6], -20, EPOCH_MS - 1000, fixed(37.0, -122.0)),
            observation(SLOT, [0xFF; 6], -20, EPOCH_MS + 3000, fixed(37.0, -122.0)),
            observation(OTHER_SLOT, [0x01; 6], -20, EPOCH_MS + 4000, Fix::none()),
            observation(SLOT, [0x01; 6], -20, EPOCH_MS + 5000, fixed(37.0, -122.0)),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(macs(&csv), ["02:02:02:02:02:02", "C3:C3:C3:C3:C3:C3"], "{csv}");
    assert_eq!(summary.rows, 2);
    assert_eq!((summary.wifi.networks, summary.wifi.sightings), (1, 1));
    assert_eq!((summary.ble.networks, summary.ble.sightings), (1, 1));
    assert_eq!(
        summary.positions,
        wartui_core::export::Positions { gps: 0, platform: 0, fixed: 2, none: 0 }
    );
    assert_eq!(summary.unpositioned, 0);
    assert_eq!(summary.unknown_kind, 0);
    assert_eq!(summary.invalid_address, 4);
    assert_eq!(summary.wifi_channel_zero, 0);
    assert_eq!(
        summary.nodes.iter().map(|n| (n.slot, n.wifi, n.ble)).collect::<Vec<_>>(),
        [(SLOT, 1, 0), (OTHER_SLOT, 0, 1)]
    );
    assert_eq!((summary.first_rx, summary.last_rx), (Some(EPOCH_MS), Some(EPOCH_MS + 1000)));
    assert_eq!(summary.last_id, Some(6));
    let stored: i64 = conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0)).unwrap();
    assert_eq!(stored, 6, "export does not remove evidence from the store");
}

#[test]
fn wigle_csv_preserves_channels_when_wifi_is_zero_or_off_pool() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            on_channel([0x02; 6], 0, EPOCH_MS),
            on_channel([0x04; 6], 13, EPOCH_MS + 1000),
            on_channel([0x06; 6], 14, EPOCH_MS + 2000),
            on_channel([0x08; 6], 169, EPOCH_MS + 3000),
            ble_observation(SLOT, [0xC3; 6], EPOCH_MS + 4000, fixed(37.0, -122.0)),
            on_channel([0; 6], 0, EPOCH_MS + 5000),
            on_channel([0x02; 6], 0, EPOCH_MS + 6000),
        ],
    );

    let (csv, summary) = export(&conn);
    let channels: Vec<_> =
        csv.lines().skip(2).map(|line| line.split(',').nth(4).unwrap()).collect();
    assert_eq!(channels, ["0", "13", "14", "169", "0"], "{csv}");
    assert_eq!(summary.rows, 5);
    assert_eq!(summary.wifi.sightings, 5);
    assert_eq!(summary.invalid_address, 1);
    assert_eq!(summary.wifi_channel_zero, 3);
    assert_eq!(summary.last_id, Some(7));
    assert_eq!(summary.wifi_bands, Bands { ghz2_4: 2, ghz5: 1, ghz6: 0, other: 1 });
}

#[test]
fn wigle_csv_counts_only_quality_and_last_id_when_all_wifi_addresses_invalid() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            on_channel([0; 6], 0, EPOCH_MS),
            observation(SLOT, [0xFF; 6], -60, EPOCH_MS + 1000, Fix::none()),
            on_channel([0x01; 6], 0, EPOCH_MS + 2000),
        ],
    );

    let (csv, summary) = export(&conn);
    assert!(macs(&csv).is_empty(), "{csv}");
    assert_eq!(
        summary,
        wartui_core::export::ExportSummary {
            invalid_address: 3,
            wifi_channel_zero: 2,
            last_id: Some(3),
            ..wartui_core::export::ExportSummary::default()
        }
    );
}

#[test]
fn wigle_csv_counts_wifi_and_ble_apart_when_capture_holds_both() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            ble_observation(SLOT, [0xCC; 6], EPOCH_MS, fixed(37.0, -122.0)),
            ble_observation(SLOT, [0xCC; 6], EPOCH_MS + 1000, fixed(37.0, -122.0)),
            // One address heard as both kinds is a network of each.
            ble_observation(SLOT, [0xAA; 6], EPOCH_MS + 2000, fixed(37.0, -122.0)),
        ],
    );

    let (_, summary) = export(&conn);
    assert_eq!(summary.wifi, KindStats { networks: 1, sightings: 1, rows: 1 });
    // AA's Bluetooth sighting is a network and a row of its own, beside its Wi-Fi one.
    assert_eq!(summary.ble, KindStats { networks: 2, sightings: 3, rows: 2 });
}

#[test]
fn wigle_csv_skips_sighting_when_kind_is_neither_wifi_nor_ble() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            ble_observation(SLOT, [0xCC; 6], EPOCH_MS, fixed(37.0, -122.0)),
        ],
    );
    let (before_csv, before) = export(&conn);

    // No build writes this kind, so only an edited file holds one.
    let rw = Connection::open(dir.path().join("wartui.db")).expect("opening for writing");
    rw.execute(
        "INSERT INTO observation (rx_at, source, slot, bssid, ssid, security, channel, freq_mhz,
                                  rssi, kind, rcoi, mfgr_id, lat, lon, alt, accuracy, pos_source,
                                  pos_at, raw_body)
         SELECT rx_at + 500, source, slot, X'DDDDDDDDDDDD', ssid, security, channel, freq_mhz,
                rssi, 'zigbee', rcoi, mfgr_id, lat, lon, alt, accuracy, pos_source, pos_at,
                raw_body
         FROM observation WHERE bssid = X'AAAAAAAAAAAA'",
        [],
    )
    .expect("inserting the foreign row");
    let zigbee_id = rw.last_insert_rowid();

    let (csv, summary) = export(&conn);
    assert!(!csv.contains("DD:DD:DD:DD:DD:DD"), "{csv}");
    assert_eq!(csv, before_csv, "the other rows are unchanged");
    assert_eq!(summary.unknown_kind, 1);
    assert_eq!((summary.wifi, summary.ble), (before.wifi, before.ble));
    assert_eq!(summary.positions, before.positions);
    // The skipped row is still walked.
    assert_eq!(summary.last_id, Some(zigbee_id));
}

#[test]
fn wigle_csv_counts_sightings_per_slot_when_two_slots_report() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(OTHER_SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS + 1000, fixed(37.0, -122.0)),
            observation(SLOT, [0xBA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            ble_observation(OTHER_SLOT, [0xCC; 6], EPOCH_MS, fixed(37.0, -122.0)),
        ],
    );

    let (_, summary) = export(&conn);
    let nodes: Vec<_> = summary.nodes.iter().map(|n| (n.slot, n.wifi, n.ble)).collect();
    // Sorted by slot, whatever order the sightings came in.
    assert_eq!(nodes, [(SLOT, 2, 0), (OTHER_SLOT, 1, 1)]);
}

#[test]
fn wigle_csv_counts_no_slot_when_slot_is_not_text() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0))]);
    // No build writes these, so only an edited file holds them: the slot's text as a blob, and a
    // name that is no slot. Each still counts in the totals.
    let rw = Connection::open(dir.path().join("wartui.db")).expect("opening for writing");
    for slot in ["X'4132'", "'C9'"] {
        rw.execute(
            &format!(
                "INSERT INTO observation (rx_at, source, slot, bssid, ssid, security, channel,
                                          freq_mhz, rssi, kind, rcoi, mfgr_id, lat, lon, alt,
                                          accuracy, pos_source, pos_at, raw_body)
                 SELECT rx_at, source, {slot}, X'BABABABABABA', ssid, security, channel, freq_mhz,
                        rssi, kind, rcoi, mfgr_id, lat, lon, alt, accuracy, pos_source, pos_at,
                        raw_body
                 FROM observation WHERE bssid = X'AAAAAAAAAAAA'"
            ),
            [],
        )
        .expect("inserting the edited row");
    }

    let (_, summary) = export(&conn);
    assert_eq!(summary.wifi.sightings, 3);
    let nodes: Vec<_> = summary.nodes.iter().map(|n| (n.slot, n.wifi, n.ble)).collect();
    assert_eq!(nodes, [(SLOT, 1, 0)]);
}

#[test]
fn wigle_csv_counts_network_once_per_band_when_heard_on_both() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            on_channel([0xAA; 6], 6, EPOCH_MS),
            on_channel([0xAA; 6], 36, EPOCH_MS + 1000),
            on_channel([0xAA; 6], 6, EPOCH_MS + 2000),
            on_channel([0xBA; 6], 149, EPOCH_MS),
            on_channel([0xBA; 6], 149, EPOCH_MS + 1000),
        ],
    );

    let (_, summary) = export(&conn);
    assert_eq!(summary.wifi.networks, 2);
    assert_eq!(summary.wifi_bands, Bands { ghz2_4: 1, ghz5: 2, ghz6: 0, other: 0 });
}

/// The fleet's `source` row, first heard `at_ms`.
fn fleet_source(at_ms: i64) -> Record {
    Record::Source(SourceSeen {
        id: SourceId::FLEET,
        kind: SourceKind::Fleet,
        radio: None,
        name: "fleet".to_owned(),
        capabilities: "1.0.0".to_owned(),
        at_ms,
    })
}

/// A sighting [`PHONE`] heard on 6 GHz `channel` at `freq_mhz`, otherwise as
/// [`phone_observation`].
fn phone_on(bssid: [u8; 6], channel: u16, freq_mhz: u16, at_ms: i64) -> Record {
    let mut record = phone_observation(bssid, at_ms);
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.channel = channel;
    obs.freq_mhz = Some(freq_mhz);
    record
}

/// `record` heard at `rssi` from `lat`, `lon`.
fn heard_at(mut record: Record, rssi: i16, lat: f64, lon: f64) -> Record {
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.rssi = rssi;
    obs.fix = fixed(lat, lon);
    record
}

#[test]
fn export_counts_network_in_ghz6_when_frequency_is_in_6_ghz_band() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            phone_source(EPOCH_MS),
            on_channel([0x02, 0, 0x5E, 0x10, 0x60, 0x01], 1, EPOCH_MS),
            // Channel 1 again, at 6 GHz: the number alone would read as 2.4 GHz.
            phone_on([0x02, 0, 0x5E, 0x10, 0x60, 0x02], 1, 5955, EPOCH_MS),
            phone_on([0x02, 0, 0x5E, 0x10, 0x60, 0x03], 37, 6135, EPOCH_MS),
        ],
    );

    let (_, summary) = export(&conn);
    assert_eq!(summary.wifi.networks, 3);
    assert_eq!(summary.wifi_bands, Bands { ghz2_4: 1, ghz5: 0, ghz6: 2, other: 0 });
}

#[test]
fn export_writes_6_ghz_channel_and_frequency_when_row_has_freq_mhz() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            phone_source(EPOCH_MS),
            phone_observation([0x02, 0, 0x5E, 0x10, 0x60, 0x01], EPOCH_MS),
        ],
    );

    let (csv, _) = export(&conn);
    let row = csv.lines().nth(2).expect("a row");
    // WiGLE's v1.6 `Channel` is the number within its band, and `Frequency` its center.
    assert!(row.contains(",37,6135,-60,"), "{row}");
}

#[test]
fn export_picks_strongest_sighting_when_two_sources_heard_network() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone_wins = [0x02, 0, 0x5E, 0x10, 0x60, 0x01];
    let node_wins = [0x02, 0, 0x5E, 0x10, 0x60, 0x02];
    let conn = write(
        &dir,
        vec![
            phone_source(EPOCH_MS),
            heard_at(on_channel(phone_wins, 6, EPOCH_MS), -70, 37.0, -122.0),
            heard_at(phone_observation(phone_wins, EPOCH_MS + 1000), -50, 37.5, -122.5),
            heard_at(on_channel(node_wins, 6, EPOCH_MS), -50, 37.0, -122.0),
            heard_at(phone_observation(node_wins, EPOCH_MS + 1000), -70, 37.5, -122.5),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(summary.rows, 2, "one window each: {csv}");
    let row = |mac: &str| csv.lines().find(|line| line.starts_with(mac)).expect("a row");
    // The stronger sighting wins, with its own channel, frequency and position, whoever heard it.
    let phone = row("02:00:5E:10:60:01");
    assert!(phone.contains(",37,6135,-50,37.5,-122.5,"), "{phone}");
    let node = row("02:00:5E:10:60:02");
    assert!(node.contains(",6,2437,-50,37,-122,"), "{node}");
}

#[test]
fn export_writes_network_when_only_host_source_heard_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            phone_source(EPOCH_MS),
            phone_observation([0x02, 0, 0x5E, 0x10, 0x60, 0x01], EPOCH_MS),
        ],
    );

    let (csv, summary) = export(&conn);
    assert_eq!(macs(&csv), ["02:00:5E:10:60:01"]);
    assert_eq!((summary.rows, summary.wifi.networks, summary.wifi.rows), (1, 1, 1));
    assert!(summary.nodes.is_empty(), "no node heard it: {:?}", summary.nodes);
}

#[test]
fn export_counts_sightings_per_source_when_host_source_heard_some() {
    let dir = tempfile::tempdir().expect("temp dir");
    // A source whose row was lost with its batch: its sightings still count.
    let unnamed = SourceId(3);
    let mut lost = phone_observation([0x02, 0, 0x5E, 0x10, 0x60, 0x05], EPOCH_MS);
    let Record::Observation(obs) = &mut lost else { unreachable!() };
    obs.origin = Origin::Host(unnamed);
    let conn = write(
        &dir,
        vec![
            fleet_source(EPOCH_MS),
            phone_source(EPOCH_MS),
            observation(
                SLOT,
                [0x02, 0, 0x5E, 0x10, 0x60, 0x01],
                -60,
                EPOCH_MS,
                fixed(37.0, -122.0),
            ),
            ble_observation(SLOT, [0x02, 0, 0x5E, 0x10, 0x60, 0x02], EPOCH_MS, fixed(37.0, -122.0)),
            phone_observation([0x02, 0, 0x5E, 0x10, 0x60, 0x01], EPOCH_MS + 1000),
            phone_observation([0x02, 0, 0x5E, 0x10, 0x60, 0x03], EPOCH_MS),
            phone_observation([0x02, 0, 0x5E, 0x10, 0x60, 0x04], EPOCH_MS),
            lost,
        ],
    );

    let (_, summary) = export(&conn);
    assert_eq!(
        summary.sources,
        [
            SourceStats {
                id: SourceId::FLEET,
                kind: Some(SourceKind::Fleet),
                radio: None,
                wifi: 1,
                ble: 1,
                cells: 0
            },
            SourceStats {
                id: PHONE,
                kind: Some(SourceKind::Phone),
                radio: Some(SourceRadio::Wifi),
                wifi: 3,
                ble: 0,
                cells: 0
            },
            SourceStats { id: unnamed, kind: None, radio: None, wifi: 1, ble: 0, cells: 0 },
        ]
    );
    let nodes: Vec<_> = summary.nodes.iter().map(|n| (n.slot, n.wifi, n.ble)).collect();
    assert_eq!(nodes, [(SLOT, 1, 1)], "the per-slot totals stay the nodes' alone");
}

#[test]
fn export_counts_fleet_sighting_without_slot_in_fleet_total() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            fleet_source(EPOCH_MS),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
        ],
    );
    // No build writes this, so only an edited file holds it: the slot's text as a blob.
    let rw = Connection::open(dir.path().join("wartui.db")).expect("opening for writing");
    rw.execute(
        "INSERT INTO observation (rx_at, source, slot, bssid, ssid, security, channel, freq_mhz,
                                  rssi, kind, rcoi, mfgr_id, lat, lon, alt, accuracy, pos_source,
                                  pos_at, raw_body)
         SELECT rx_at, source, X'4132', X'BABABABABABA', ssid, security, channel, freq_mhz, rssi,
                kind, rcoi, mfgr_id, lat, lon, alt, accuracy, pos_source, pos_at, raw_body
         FROM observation WHERE bssid = X'AAAAAAAAAAAA'",
        [],
    )
    .expect("inserting the edited row");

    let (_, summary) = export(&conn);
    let nodes: Vec<_> = summary.nodes.iter().map(|n| (n.slot, n.wifi, n.ble)).collect();
    assert_eq!(nodes, [(SLOT, 1, 0)]);
    let fleet: Vec<_> = summary.sources.iter().map(|s| (s.id, s.wifi, s.ble)).collect();
    assert_eq!(fleet, [(SourceId::FLEET, 2, 0)]);
}

#[test]
fn wigle_csv_tallies_position_sources_when_fix_source_varies() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gps = Fix { source: PositionSource::Gps, ..fixed(37.0, -122.0) };
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, gps),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS + 1000, gps),
            observation(SLOT, [0xBA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            observation(SLOT, [0xCC; 6], -60, EPOCH_MS, Fix::none()),
        ],
    );

    let (_, summary) = export(&conn);
    assert_eq!(
        summary.positions,
        wartui_core::export::Positions { gps: 2, platform: 0, fixed: 1, none: 1 }
    );
}

#[test]
fn wigle_csv_counts_platform_sighting_when_a_phone_placed_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let platform =
        Fix { source: PositionSource::Platform, at_ms: Some(EPOCH_MS), ..fixed(37.0, -122.0) };
    let conn = write(&dir, vec![observation(SLOT, [0xAA; 6], -60, EPOCH_MS, platform)]);

    let (csv, summary) = export(&conn);
    let positions = wartui_core::export::Positions { gps: 0, platform: 1, fixed: 0, none: 0 };
    assert_eq!(summary.positions, positions);
    assert_eq!(macs(&csv), ["AA:AA:AA:AA:AA:AA"], "{csv}");
    assert_eq!(summary.rows, 1);
}

/// Three networks heard a minute apart, stored as ids 1, 2 and 3, so a range can end
/// between any two of them.
fn three_sightings() -> Vec<Record> {
    vec![
        observation(SLOT, [0xA0; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
        observation(SLOT, [0xA2; 6], -60, EPOCH_MS + 60_000, fixed(37.0, -122.0)),
        observation(SLOT, [0xA4; 6], -60, EPOCH_MS + 120_000, fixed(37.0, -122.0)),
    ]
}

/// The MACs a CSV's rows name, in order.
fn macs(csv: &str) -> Vec<&str> {
    csv.lines().skip(2).filter_map(|line| line.split(',').next()).collect()
}

/// The default filter, leaving out Wi-Fi sightings of `ssid`.
fn excluding(ssid: &[u8]) -> ExportFilter {
    ExportFilter { excluded_ssids: HashSet::from([ssid.to_vec()]), ..ExportFilter::default() }
}

/// A Wi-Fi sighting of `ssid`, otherwise as [`observation`].
fn named(bssid: [u8; 6], ssid: &[u8], at_ms: i64) -> Record {
    let mut record = observation(SLOT, bssid, -60, at_ms, fixed(37.0, -122.0));
    let Record::Observation(obs) = &mut record else { unreachable!() };
    obs.ssid = ssid.to_vec();
    record
}

#[test]
fn wigle_csv_leaves_out_wifi_sightings_when_ssid_is_excluded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            named([0xA0; 6], b"HomeNet", EPOCH_MS),
            named([0xA2; 6], b"Cafe", EPOCH_MS + 1000),
            named([0xA0; 6], b"HomeNet", EPOCH_MS + 2000),
            named([0xA4; 6], b"HomeNet", EPOCH_MS + 3000),
        ],
    );

    let (csv, summary) = export_with(&conn, &excluding(b"HomeNet"));
    assert_eq!(macs(&csv), ["A2:A2:A2:A2:A2:A2"], "{csv}");
    assert_eq!(summary.excluded_ssid, 3);
    assert_eq!(summary.rows, 1);
    assert_eq!((summary.wifi.networks, summary.wifi.sightings, summary.wifi.rows), (1, 1, 1));
    assert_eq!(
        summary.positions,
        wartui_core::export::Positions { gps: 0, platform: 0, fixed: 1, none: 0 }
    );
}

#[test]
fn wigle_csv_keeps_ble_sighting_when_name_matches_excluded_ssid() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(&dir, vec![ble_observation(SLOT, [0xC3; 6], EPOCH_MS, fixed(37.0, -122.0))]);

    // `ble_observation` stores the name `example`, and the exclusion is for Wi-Fi only.
    let (csv, summary) = export_with(&conn, &excluding(b"example"));
    assert_eq!(macs(&csv), ["C3:C3:C3:C3:C3:C3"], "{csv}");
    assert!(csv.contains("C3:C3:C3:C3:C3:C3,example,"), "and its name is in the row: {csv}");
    assert_eq!(summary.excluded_ssid, 0);
    assert_eq!(summary.ble.rows, 1);
}

#[test]
fn wigle_csv_moves_last_id_when_final_sighting_is_excluded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![named([0xA0; 6], b"Cafe", EPOCH_MS), named([0xA2; 6], b"HomeNet", EPOCH_MS + 1000)],
    );

    let (csv, summary) = export_with(&conn, &excluding(b"HomeNet"));
    assert_eq!(macs(&csv), ["A0:A0:A0:A0:A0:A0"], "{csv}");
    // The excluded sighting is the last one stored, and the walk still passed it.
    assert_eq!(summary.last_id, Some(2));
}

#[test]
fn store_reads_last_upload_for_its_site_when_another_site_uploaded_later() {
    let dir = tempfile::tempdir().expect("temp dir");
    write(&dir, three_sightings());
    let rw = open_readwrite(&dir.path().join("wartui.db")).expect("opening read-write");
    record_upload(&rw, UploadSite::Wdgwars, EPOCH_MS + 30_000, "7, 8", 1).expect("recording");
    record_upload(&rw, UploadSite::Wigle, EPOCH_MS + 150_000, "20261122-00042", 3)
        .expect("recording");

    let wdgwars = last_upload(&rw, UploadSite::Wdgwars).expect("reading").expect("a record");
    assert_eq!(
        (wdgwars.jobs.as_str(), wdgwars.uploaded_at_ms, wdgwars.rows),
        ("7, 8", EPOCH_MS + 30_000, 1)
    );
    let wigle = last_upload(&rw, UploadSite::Wigle).expect("reading").expect("a record");
    assert_eq!(
        (wigle.jobs.as_str(), wigle.uploaded_at_ms, wigle.rows),
        ("20261122-00042", EPOCH_MS + 150_000, 3)
    );
}

#[test]
fn store_reads_newest_upload_for_site_when_it_has_several() {
    let dir = tempfile::tempdir().expect("temp dir");
    write(&dir, three_sightings());
    let rw = open_readwrite(&dir.path().join("wartui.db")).expect("opening read-write");
    assert_eq!(last_upload(&rw, UploadSite::Wdgwars).expect("reading"), None);
    record_upload(&rw, UploadSite::Wdgwars, EPOCH_MS + 30_000, "7", 3).expect("recording");
    record_upload(&rw, UploadSite::Wdgwars, EPOCH_MS + 90_000, "8", 3).expect("recording");

    let newest = last_upload(&rw, UploadSite::Wdgwars).expect("reading").expect("a record");
    assert_eq!(
        (newest.jobs.as_str(), newest.uploaded_at_ms, newest.rows),
        ("8", EPOCH_MS + 90_000, 3)
    );
}

/// A `host_status` row sampled at `at_ms`.
fn sampled_at(at_ms: i64) -> Record {
    Record::HostStatus(HostStatus { at_ms, ..host_status(None, None, None, None, None) })
}

/// The capture [`write`] made in `dir`, as a crash leaves one: with no `ended_at`, started at
/// [`EPOCH_MS`], and a `host_status` row at each of `samples`.
fn cut_off(dir: &tempfile::TempDir, samples: &[i64]) -> Connection {
    let records = samples.iter().map(|&at| sampled_at(at)).collect();
    write(dir, records);
    let rw = open_readwrite(&dir.path().join("wartui.db")).expect("opening read-write");
    rw.execute("UPDATE capture SET ended_at = NULL", []).expect("clearing the end");
    rw
}

#[test]
fn is_running_says_no_when_capture_has_ended() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Its last sample is fresh, and its end still says it is over.
    let conn = write(&dir, vec![sampled_at(EPOCH_MS)]);
    assert!(!is_running(&conn, EPOCH_MS + 1_000).expect("reading"));
}

#[test]
fn is_running_says_yes_when_host_status_is_fresh() {
    let dir = tempfile::tempdir().expect("temp dir");
    // An hour into the run: the newest sample decides, not the start or an earlier sample.
    let conn = cut_off(&dir, &[EPOCH_MS, EPOCH_MS + 3_600_000]);
    assert!(is_running(&conn, EPOCH_MS + 3_605_000).expect("reading"));
    assert!(is_running(&conn, EPOCH_MS + 3_610_000).expect("reading"), "at the limit");
}

#[test]
fn is_running_says_no_when_host_status_is_stale() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = cut_off(&dir, &[EPOCH_MS + 3_600_000]);
    assert!(!is_running(&conn, EPOCH_MS + 3_610_001).expect("reading"));
}

#[test]
fn is_running_reads_start_when_there_is_no_host_status() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = cut_off(&dir, &[]);
    assert!(is_running(&conn, EPOCH_MS + 2_000).expect("reading"));
    assert!(!is_running(&conn, EPOCH_MS + 60_000).expect("reading"));
}

#[test]
fn is_running_says_yes_when_clock_is_slightly_behind_last_sample() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = cut_off(&dir, &[EPOCH_MS + 60_000]);
    assert!(is_running(&conn, EPOCH_MS + 55_000).expect("reading"));
    assert!(!is_running(&conn, EPOCH_MS).expect("reading"), "a minute behind");
}

/// Sightings `fold_wal`'s fixture writes.
const LEFT_OPEN_ROWS: i64 = 20;

/// The sightings in the capture at `path`, read with no version check.
fn sightings_in(path: &std::path::Path) -> rusqlite::Result<i64> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0))
}

/// A capture a killed process left: a copy of a `.db` and its `-wal`, taken while a `Store` held
/// the original open, in `dir`. Every row is in the `-wal`.
fn left_open(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let original = dir.path().join("original.db");
    let mut config = StoreConfig::new(&original);
    config.batch_interval = Duration::from_millis(10);
    // Nothing copies the WAL back while the store runs.
    config.checkpoint = Checkpoint::Inline;
    config.wal_autocheckpoint_pages = Some(1_000_000);
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");
    let rows: Vec<Record> = (0..LEFT_OPEN_ROWS as u8)
        .map(|m| observation(SLOT, [0x02, 0, 0, 4, 0, m], -60, EPOCH_MS, fixed(37.0, -122.0)))
        .collect();
    assert_eq!(store.submit(rows), 0);
    wait_for("the rows to commit", || sightings_in(&original).is_ok_and(|n| n == LEFT_OPEN_ROWS));

    let copy = dir.path().join("copy.db");
    std::fs::copy(&original, &copy).expect("copying the database");
    std::fs::copy(dir.path().join("original.db-wal"), dir.path().join("copy.db-wal"))
        .expect("copying the WAL");
    store.close();
    let wal = std::fs::metadata(dir.path().join("copy.db-wal")).expect("the copied WAL").len();
    assert!(wal > 0, "the copied WAL is empty");
    // The `.db` alone holds none of the rows.
    let alone = dir.path().join("alone.db");
    std::fs::copy(&copy, &alone).expect("copying the database alone");
    assert!(sightings_in(&alone).unwrap_or(0) < LEFT_OPEN_ROWS, "the rows are in the file already");
    copy
}

/// Move the WAL beside `db` away, if one is left, so only the `.db` is read.
fn without_wal(db: &std::path::Path) {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    let wal = std::path::PathBuf::from(wal);
    if wal.exists() {
        std::fs::rename(&wal, db.with_extension("moved-wal")).expect("moving the WAL away");
    }
}

#[test]
fn store_folds_wal_into_database_when_capture_was_left_open() {
    let dir = tempfile::tempdir().expect("temp dir");
    let copy = left_open(&dir);

    fold_wal(&copy).expect("folding the WAL");

    without_wal(&copy);
    assert_eq!(sightings_in(&copy).expect("reading the copy"), LEFT_OPEN_ROWS);
}

#[test]
fn store_folds_wal_into_database_when_capture_has_another_schema_version() {
    let dir = tempfile::tempdir().expect("temp dir");
    let copy = left_open(&dir);
    // Held open through the fold, so its close copies nothing back itself.
    let other = Connection::open(&copy).expect("opening the copy");
    other.pragma_update(None, "user_version", 99).expect("stamping");

    fold_wal(&copy).expect("folding the WAL");
    drop(other);

    without_wal(&copy);
    assert_eq!(sightings_in(&copy).expect("reading the copy"), LEFT_OPEN_ROWS);
    let version: i32 = Connection::open(&copy)
        .and_then(|conn| conn.pragma_query_value(None, "user_version", |row| row.get(0)))
        .expect("reading the version");
    assert_eq!(version, 99);
}

#[test]
fn store_refuses_to_fold_when_file_is_not_a_database() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let wal = dir.path().join("wartui.db-wal");
    std::fs::write(&path, vec![b'x'; 4096]).expect("writing the file");
    std::fs::write(&wal, vec![b'y'; 4096]).expect("writing its WAL");

    let folded = fold_wal(&path);

    assert!(matches!(folded, Err(StoreError::Sqlite(_))), "{folded:?}");
    assert_eq!(std::fs::read(&path).expect("rereading"), vec![b'x'; 4096]);
    // Left for the caller, who shares it beside the file.
    assert_eq!(std::fs::read(&wal).expect("rereading the WAL"), vec![b'y'; 4096]);
}

/// The LTE cell `cell` on the test network's `mnc`.
fn lte(mnc: &str, cell: i64) -> CellId {
    CellId::new(CellTech::Lte, "001", mnc, 1_234, cell).expect("a full identity")
}

/// A phone's cellular radio.
const PHONE_CELL: SourceId = SourceId(4);

/// A sighting of `cell` that [`PHONE_CELL`] heard at `dbm`, its operator unnamed.
fn cell_observation(cell: CellId, dbm: i16, at_ms: i64, fix: Fix) -> CellObservation {
    CellObservation {
        rx_at_ms: at_ms,
        source: PHONE_CELL,
        cell,
        arfcn: Some(5_110),
        operator: None,
        dbm,
        fix,
    }
}

/// `seen`, on the network of an operator called `name`.
fn on_network_of(seen: CellObservation, name: &str) -> Record {
    Record::Cell(CellObservation { operator: OperatorName::new(name), ..seen })
}

/// The ids of `table`'s rows, in order.
fn ids(conn: &Connection, table: &str) -> Vec<i64> {
    conn.prepare(&format!("SELECT id FROM {table} ORDER BY id"))
        .expect("the table")
        .query_map([], |r| r.get(0))
        .expect("its ids")
        .collect::<Result<_, _>>()
        .expect("integers")
}

#[test]
fn store_writes_every_cell_column_when_cell_recorded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fix = Fix { accuracy: Some(4.5), at_ms: Some(EPOCH_MS - 200), ..fixed(37.0, -122.0) };
    let conn = write(
        &dir,
        vec![on_network_of(cell_observation(lte("01", 56_789), -95, EPOCH_MS, fix), "Test Net")],
    );
    assert_insert_names_every_column(&conn, "cell_observation");

    let (tech, mcc, mnc, operator): (String, String, String, String) = conn
        .query_row("SELECT tech, mcc, mnc, operator FROM cell_observation", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .unwrap();
    assert_eq!([tech, mcc, mnc, operator], ["lte", "001", "01", "Test Net"]);
    let numbers: Vec<i64> = conn
        .query_row(
            "SELECT id, rx_at, source, area, cell_id, arfcn, dbm, pos_at FROM cell_observation",
            [],
            |r| (0..8).map(|n| r.get(n)).collect(),
        )
        .unwrap();
    assert_eq!(numbers, [1, EPOCH_MS, 4, 1_234, 56_789, 5_110, -95, EPOCH_MS - 200]);
    let (lat, lon, alt, accuracy, pos_source): (f64, f64, f64, f64, String) = conn
        .query_row("SELECT lat, lon, alt, accuracy, pos_source FROM cell_observation", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap();
    assert_eq!((lat, lon, alt, accuracy), (37.0, -122.0, 16.0, 4.5));
    assert_eq!(pos_source, "static");
}

#[test]
fn store_numbers_sightings_in_one_sequence_when_cells_and_networks_interleave() {
    let dir = tempfile::tempdir().expect("temp dir");
    let network = |n| observation(SLOT, [0x02, 0, 0, 0, 0, n], -60, EPOCH_MS, Fix::none());
    let cell = |n| Record::Cell(cell_observation(lte("01", n), -95, EPOCH_MS, Fix::none()));
    let conn = write(
        &dir,
        // A row of another table takes no number.
        vec![network(1), cell(2), cell(3), raw_frame(), network(4), cell(5)],
    );
    assert_eq!(ids(&conn, "observation"), [1, 4]);
    assert_eq!(ids(&conn, "cell_observation"), [2, 3, 5]);
    let (_, summary) = export(&conn);
    assert_eq!(summary.last_id, Some(5));
}

#[test]
fn store_never_repeats_a_sighting_id_when_a_batch_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = store(&dir);
    refuse_raw_frames(&path);
    let network = |n| observation(SLOT, [0x02, 0, 0, 0, 0, n], -60, EPOCH_MS, Fix::none());
    let cell = |n| Record::Cell(cell_observation(lte("01", n), -95, EPOCH_MS, Fix::none()));
    assert_eq!(store.submit(vec![network(1), cell(1)]), 0);
    wait_for("the first batch", || store.stats().written == 2);
    assert_eq!(store.submit(vec![network(2), cell(2), raw_frame()]), 0);
    wait_for("a batch to fail", || store.stats().failed > 0);
    assert_eq!(store.submit(vec![cell(3), network(3)]), 0);
    let report = store.close();

    let conn = open_readonly(&path).expect("reopening read-only");
    let mut all = ids(&conn, "observation");
    all.extend(ids(&conn, "cell_observation"));
    let distinct: HashSet<i64> = all.iter().copied().collect();
    assert_eq!(distinct.len(), all.len(), "{all:?}");
    assert_eq!(all.len() as u64, report.written);
    assert!(all.contains(&5) && all.contains(&6), "a failed batch's ids are not reused: {all:?}");
}

#[test]
fn bounds_ends_at_last_cell_when_capture_ends_in_cells() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, fixed(37.0, -122.0)),
            Record::Cell(cell_observation(lte("01", 1), -95, EPOCH_MS, fixed(37.0, -122.0))),
            Record::Cell(cell_observation(lte("01", 2), -95, EPOCH_MS, fixed(37.0, -122.0))),
        ],
    );
    let all = ExportFilter::default();
    assert_eq!(bounds(&conn, &all).unwrap(), (0, 3));
    let ranged = ExportFilter { after: Some(1), through: Some(2), ..all };
    assert_eq!(bounds(&conn, &ranged).unwrap(), (1, 2));
    // The range holds the first cell alone.
    let (csv, summary) = export_with(&conn, &ranged);
    assert_eq!((summary.rows, summary.cells.rows, summary.last_id), (1, 1, Some(2)), "{csv}");
}

#[test]
fn bounds_ends_at_last_network_when_capture_ends_in_networks() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = write(
        &dir,
        vec![
            Record::Cell(cell_observation(lte("01", 1), -95, EPOCH_MS, Fix::none())),
            observation(SLOT, [0xAA; 6], -60, EPOCH_MS, Fix::none()),
        ],
    );
    assert_eq!(bounds(&conn, &ExportFilter::default()).unwrap(), (0, 2));
}

#[test]
fn export_keeps_leading_zero_when_mnc_has_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let at = fixed(37.0, -122.0);
    let conn = write(
        &dir,
        vec![
            on_network_of(cell_observation(lte("01", 56_789), -95, EPOCH_MS, at), "Test Net"),
            Record::Cell(CellObservation {
                arfcn: None,
                ..cell_observation(lte("001", 56_789), -90, EPOCH_MS, at)
            }),
        ],
    );
    let (csv, summary) = export(&conn);
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    assert_eq!(
        rows,
        [
            "001001_1234_56789,,LTE;001001,2026-05-01 13:34:37,,,-90,37,-122,16,0,,,LTE",
            "00101_1234_56789,Test Net,LTE;00101,2026-05-01 13:34:37,5110,,-95,37,-122,16,0,,,LTE",
        ]
    );
    assert_eq!(summary.cells, KindStats { networks: 2, sightings: 2, rows: 2 });
}

#[test]
fn export_names_each_technology_when_cells_are_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let techs = [CellTech::Gsm, CellTech::Wcdma, CellTech::Lte, CellTech::Nr];
    let records = techs
        .into_iter()
        .map(|tech| {
            let cell = CellId::new(tech, "001", "01", 7, 8).expect("a full identity");
            Record::Cell(cell_observation(cell, -95, EPOCH_MS, fixed(37.0, -122.0)))
        })
        .collect();
    let (csv, _) = export(&write(&dir, records));
    // One key for all four, so the technology is what tells them apart.
    for word in ["GSM", "WCDMA", "LTE", "NR"] {
        let rows = csv.lines().filter(|row| {
            row.starts_with(&format!("00101_7_8,,{word};00101,"))
                && row.ends_with(&format!(",{word}"))
        });
        assert_eq!(rows.count(), 1, "{word}: {csv}");
    }
}

#[test]
fn export_writes_strongest_placed_cell_when_window_folds() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cell = lte("01", 56_789);
    let hour = 3_600_000;
    let conn = write(
        &dir,
        vec![
            // The strongest has no position, so the stronger of the placed is sent, at the
            // window's start.
            Record::Cell(cell_observation(cell, -70, EPOCH_MS, Fix::none())),
            Record::Cell(cell_observation(cell, -99, EPOCH_MS + 1_000, fixed(37.1, -122.1))),
            Record::Cell(cell_observation(cell, -90, EPOCH_MS + 2_000, fixed(37.2, -122.2))),
            // As strong, and later.
            Record::Cell(cell_observation(cell, -90, EPOCH_MS + 3_000, fixed(37.3, -122.3))),
            // Past the first window.
            Record::Cell(cell_observation(cell, -101, EPOCH_MS + hour + 1, fixed(37.4, -122.4))),
        ],
    );
    let (csv, summary) = export(&conn);
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    assert_eq!(rows.len(), 2, "{csv}");
    assert!(rows[0].contains(",2026-05-01 13:34:37,5110,,-90,37.2,-122.2,"), "{}", rows[0]);
    assert!(rows[1].contains(",-101,37.4,-122.4,"), "{}", rows[1]);
    assert_eq!(summary.cells, KindStats { networks: 1, sightings: 5, rows: 2 });
    assert_eq!((summary.rows, summary.unpositioned, summary.sightings()), (2, 0, 5));
    assert_eq!((summary.positions.fixed, summary.positions.none), (4, 1));
    assert_eq!((summary.first_rx, summary.last_rx), (Some(EPOCH_MS), Some(EPOCH_MS + hour + 1)));

    // WiGLE takes every placed sighting.
    let unfolded = ExportFilter { recapture_secs: None, ..ExportFilter::default() };
    let (csv, summary) = export_with(&conn, &unfolded);
    assert_eq!(csv.lines().skip(2).count(), 4, "{csv}");
    assert_eq!((summary.rows, summary.unpositioned), (4, 1));
}

#[test]
fn export_takes_operator_from_window_when_submitted_cell_names_none() {
    let dir = tempfile::tempdir().expect("temp dir");
    let at = fixed(37.0, -122.0);
    let (before, after) = (lte("01", 1), lte("01", 2));
    let conn = write(
        &dir,
        vec![
            on_network_of(cell_observation(before, -99, EPOCH_MS, at), "Before"),
            Record::Cell(cell_observation(before, -90, EPOCH_MS + 1_000, at)),
            Record::Cell(cell_observation(after, -90, EPOCH_MS, at)),
            // From a sighting with no position too. A comma, a quote and a newline, which must
            // not break the row.
            on_network_of(
                cell_observation(after, -99, EPOCH_MS + 1_000, Fix::none()),
                "A, \"B\"\n",
            ),
            // The next window lends nothing back, and takes nothing.
            Record::Cell(cell_observation(before, -90, EPOCH_MS + 7_200_000, at)),
        ],
    );
    let (csv, _) = export(&conn);
    let rows: Vec<&str> = csv.lines().skip(2).collect();
    assert_eq!(rows.len(), 3, "{csv}");
    assert!(rows[0].starts_with("00101_1234_1,Before,LTE;00101,"), "{csv}");
    assert!(rows[1].starts_with("00101_1234_2,\"A, \"\"B\"\""), "{csv}");
    assert!(rows[2].starts_with("00101_1234_1,,LTE;00101,"), "{csv}");
}

#[test]
fn export_orders_rows_by_time_when_capture_holds_cells_and_networks() {
    let dir = tempfile::tempdir().expect("temp dir");
    let at = fixed(37.0, -122.0);
    let network =
        |n, secs: i64| observation(SLOT, [0x02, 0, 0, 0, 0, n], -60, EPOCH_MS + secs * 1_000, at);
    let cell = |n, secs: i64| {
        Record::Cell(cell_observation(lte("01", n), -95, EPOCH_MS + secs * 1_000, at))
    };
    let records = vec![
        phone_source(EPOCH_MS),
        network(1, 0),
        cell(9, 1),
        network(2, 2),
        cell(3, 2),
        cell(4, 3),
    ];
    let conn = write(&dir, records);
    let (csv, summary) = export(&conn);
    assert_eq!(
        macs(&csv),
        ["02:00:00:00:00:01", "00101_1234_9", "00101_1234_3", "02:00:00:00:00:02", "00101_1234_4"]
    );
    assert_eq!((summary.wifi.rows, summary.cells.rows, summary.rows), (2, 3, 5));
    let cells: Vec<_> = summary.sources.iter().map(|s| (s.id, s.wifi, s.ble, s.cells)).collect();
    assert_eq!(cells, [(SourceId::FLEET, 2, 0, 0), (PHONE_CELL, 0, 0, 3)]);
}

#[test]
fn export_keeps_cell_when_its_operator_is_an_excluded_ssid() {
    let dir = tempfile::tempdir().expect("temp dir");
    let seen = cell_observation(lte("01", 1), -95, EPOCH_MS, fixed(37.0, -122.0));
    let conn = write(&dir, vec![on_network_of(seen, "Test Net")]);
    let (_, summary) = export_with(&conn, &excluding(b"Test Net"));
    assert_eq!((summary.rows, summary.excluded_ssid), (1, 0));
}

#[test]
fn export_counts_cell_as_unknown_when_its_identity_does_not_parse() {
    let dir = tempfile::tempdir().expect("temp dir");
    drop(write(
        &dir,
        vec![Record::Cell(cell_observation(lte("01", 1), -95, EPOCH_MS, fixed(37.0, -122.0)))],
    ));
    let conn = open_readwrite(&dir.path().join("wartui.db")).expect("reopening");
    conn.execute_batch(
        "INSERT INTO cell_observation (id, rx_at, source, tech, mcc, mnc, area, cell_id, dbm,
                                       lat, lon, pos_source)
         VALUES (2, 1, 4, 'cdma', '001', '01', 1, 1, -90, 37, -122, 'static'),
                (3, 1, 4, 'lte', '1,1', '01', 1, 1, -90, 37, -122, 'static')",
    )
    .expect("two rows no build writes");
    let (csv, summary) = export(&conn);
    assert_eq!((summary.rows, summary.unknown_kind, summary.unknown_cells), (1, 2, 2), "{csv}");
    assert_eq!((summary.cells.sightings, summary.last_id), (1, Some(3)));
}
