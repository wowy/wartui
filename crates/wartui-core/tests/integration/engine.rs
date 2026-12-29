//! The engine's rules, checked against a clock the test invents.
//!
//! Every one of these is a rule that would otherwise only be observable by
//! watching real hardware for a minute or more. Asserting them in microseconds
//! is the whole reason the engine reads no clock of its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use indexmap::IndexSet;
use wartui_bridge::sim::minor_behind;
use wartui_bridge::{BridgeCore, BridgeInfo, DisconnectCause, LinkEvent, USB_TOOK_DEVICE};
use wartui_core::ActionBatch;
use wartui_core::aid::{AidFiles, SavedAid, SavedPosition};
use wartui_core::engine::{
    ANSWER_WAIT, ASK_GAP, AidAction, AidEvent, BOOT_QUIET, Command, Counters, DEAF_FLOOR_2GHZ,
    DEAF_FLOOR_5GHZ, DEAF_MIN_DWELLS, DEAF_MIN_FRAMES, DEAF_QUIET_DWELLS, DEAF_QUIET_FRAMES,
    DUMP_AFTER_FIX, DUMP_EVERY, DUMP_GIVE_UP, DeafTry, EngineConfig, Event, FleetEngine,
    HostSample, NO_CARRIER, NodeState, NodeView, Now, POSITION_ACC_M, StopReason, StorePeaks,
    StoreStats, TIME_ACC, Verdict, WriteFailure, board_text, power_cycled_text, sd_formatted_text,
    verdict,
};
use wartui_core::feed::{FeedLoss, FixFeed, LocationFix, Pushed};
use wartui_core::gps::{Gps, GpsStatus};
use wartui_core::health::Health;
use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, PositionSource, StandDown, Tier};
use wartui_core::record::{
    BatchGap, BridgeStatusSeen, Calibration, CalibrationOutcome, DeafAction, DeafPair, DeafTier,
    HostLink, HostStatus, Listen, NodePanic, NodeSeen, Origin, PowerCycled, Record, ShareChange,
    SourceId, SourceKind,
};
use wartui_core::space::{RESERVE, WARN};
use wartui_core::ubx::{
    AidReply, DEFAULT_RATE_HZ, Packet, mga_dbd_poll, mga_ini_pos_llh, mga_ini_time_utc, valset_rate,
};
use wartui_proto::bus::{
    Board, Capabilities, DieTemp, DownType, Heartbeat as HeartbeatMsg, LISTEN_MAX, ListenChannel,
    ListenMsg, MAX_SLOTS, NODE_VERSION, NodeBoard, NodeBus, PANIC_MAX, PanicMsg, Recalibrated,
    Recalibration, RecordKind, Security, SightingBatchWriter, SightingMsg, Slot, UpType,
    UpdateState, UpdateStatus, Vdd, Version,
};
use wartui_proto::fan::{FanDuty, FanStats};
use wartui_proto::fleet::{BRIDGE_ID, Report, ScanMode, Share};
use wartui_proto::link::{
    BluetoothStatus, BridgeHealth, BridgeToHost, Central, FromNodeBody, GPS_BUS_REFUSED,
    GPS_RECEIVER_ANSWERED, GPS_WRITE_MAX, HostOwner, HostToBridge, LinkError, LogStr, LoopPhase,
    NO_GPS_RECEIVER, PairWindow, PowerOutcome, QueueId, QueueStat, QueueStats, RadioLinkStats,
    SdFormatOutcome, SdLog, SdLogState, SdState, SdStatus, Standing, SupplyStats, Undelivered,
};
use wartui_proto::mac::Mac;
use wartui_proto::node::ASSIGNED_BEAT_MS;
use wartui_proto::plan::{
    ChannelPool, ChannelSet, NUM_SCAN_CHANNELS, PlanSettings, Planner, SparseNodes,
};
use wartui_proto::radio_link::{BleCounters, RadioHealth};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::SdSpeed;

const NODE: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x84];
const OTHER: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x85];
const THIRD: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x86];
const EPOCH_MS: i64 = 1_777_642_477_000;

/// A clock the test drives by hand.
pub(crate) struct Clock {
    base: Instant,
}

impl Clock {
    pub(crate) fn new() -> Self {
        Self { base: Instant::now() }
    }

    pub(crate) fn at(&self, secs: u64) -> Now {
        self.at_ms(secs * 1000)
    }

    /// Millisecond resolution, for the tests that care how fast the host is
    /// reading the link rather than how much time has passed.
    pub(crate) fn at_ms(&self, ms: u64) -> Now {
        Now {
            mono: self.base + Duration::from_millis(ms),
            unix_ms: EPOCH_MS + i64::try_from(ms).expect("test clock fits"),
        }
    }
}

/// An engine whose bridge has reported the default pool, as a run's first `Status` does.
fn engine(config: EngineConfig, clock: &Clock) -> FleetEngine {
    engine_on(ChannelPool::default(), config, clock)
}

/// An engine whose bridge has reported `pool`.
///
/// The default pool is `All`; a test that asserts the shape of a pool names the
/// one it means, so its arithmetic does not move when the default does.
fn engine_on(pool: ChannelPool, config: EngineConfig, clock: &Clock) -> FleetEngine {
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(pool_status(pool), clock.at(0));
    engine
}

/// Every slot on the bus, as a `Status` from a full carrier reports it.
const ALL_PRESENT: u32 = (1 << MAX_SLOTS) - 1;

/// A `Status` with every counter zero and every slot present, reporting `pool`: where the planner
/// learns its pool.
fn pool_status(pool: ChannelPool) -> Event {
    slots_status(pool, ALL_PRESENT)
}

/// [`pool_status`] showing only the slots in `present`.
fn slots_status(pool: ChannelPool, present: u32) -> Event {
    Event::Link(LinkEvent::Message(BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 0,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool,
        planner: BRIDGE_PLANNER.get(),
        scan: BRIDGE_SCAN.get(),
        ble: BRIDGE_BLE.get(),
        present,
        sd: None,
        bluetooth: Default::default(),
        health: Default::default(),
    }))
}

thread_local! {
    /// The Bluetooth slot the calling test's bridge picked, which every `Status` above reports.
    static BRIDGE_BLE: std::cell::Cell<Option<Slot>> = const { std::cell::Cell::new(None) };
    /// The mode the calling test's bridge scans in, which every `Status` above reports.
    static BRIDGE_SCAN: std::cell::Cell<ScanMode> = const { std::cell::Cell::new(ScanMode::Stopped) };
    /// The planner the calling test's bridge deals with, which every `Status` above reports.
    static BRIDGE_PLANNER: std::cell::Cell<PlanSettings> = const { std::cell::Cell::new(PlanSettings::DEFAULT) };
}

/// A `Status` reporting `mode`, on the default pool with every slot present.
pub(crate) fn scan_status(mode: ScanMode) -> Event {
    BRIDGE_SCAN.set(mode);
    pool_status(ChannelPool::default())
}

/// A `Fleet` report in `mode`, giving each `(node, epoch, ble)` a share in the node's slot: the
/// Bluetooth scan, or one channel.
fn fleet(mode: ScanMode, shares: &[(Mac, u8, bool)]) -> Event {
    let mut report = Report {
        mode,
        pool: ChannelPool::default(),
        shares: Default::default(),
        unreachable: ChannelSet::empty(),
    };
    for &(mac, epoch, ble) in shares {
        let channels = if ble { ChannelSet::empty() } else { ChannelSet::from_bits(1) };
        let share = Share { slot: slot_of(mac), epoch, ble, channels };
        report.shares.push(share).expect("a share per slot");
    }
    Event::Link(LinkEvent::Message(BridgeToHost::Fleet(report)))
}

/// `mac` holding a share under `epoch`: the bridge's plan gives it one, and its live heartbeat
/// reports it.
fn holding_share(engine: &mut FleetEngine, clock: &Clock, mac: Mac, epoch: u8, at: u64) {
    engine.handle(fleet(ScanMode::Wifi, &[(mac, epoch, false)]), clock.at(at));
    engine.handle(heartbeat_holding(mac, 1, epoch), clock.at(at));
}

/// Every slot but `mac`'s present.
fn without(mac: Mac) -> u32 {
    ALL_PRESENT & !slot_of(mac).bit()
}

thread_local! {
    /// Which slot each node a test names sits in. Each test runs on a thread of its
    /// own, so each starts with an empty bus.
    static SEATS: RefCell<HashMap<Mac, Slot>> = RefCell::new(HashMap::new());
}

/// The slot `mac` sits in: the next free one the first time a test names it.
fn slot_of(mac: Mac) -> Slot {
    SEATS.with_borrow_mut(|seats| {
        let next = u8::try_from(seats.len()).expect("a handful of nodes");
        *seats.entry(mac).or_insert_with(|| {
            Slot::from_u8(next).unwrap_or_else(|| panic!("more than {MAX_SLOTS} nodes in a test"))
        })
    })
}

/// A record of type `kind` from `slot`, stamped `rx_us` by the bridge.
fn from_slot(slot: Slot, kind: u8, body: &[u8], rx_us: u32) -> Event {
    Event::Link(LinkEvent::Message(BridgeToHost::FromNode {
        slot,
        rx_us,
        kind,
        body: FromNodeBody::from_slice(body).expect("fits"),
    }))
}

/// A record from `src`'s slot.
fn rx(src: Mac, kind: UpType, body: &[u8]) -> Event {
    rx_at(src, kind, body, 0)
}

/// A record carrying the bridge's own microsecond stamp, which is what tells a
/// host reading live from one draining a backlog.
fn rx_at(src: Mac, kind: UpType, body: &[u8], rx_us: u32) -> Event {
    from_slot(slot_of(src), kind.as_u8(), body, rx_us)
}

/// A sighting batch from `src`'s slot.
fn sightings(src: Mac, body: &[u8]) -> Event {
    sightings_at(src, body, 0)
}

fn sightings_at(src: Mac, body: &[u8], rx_us: u32) -> Event {
    rx_at(src, UpType::Sightings, body, rx_us)
}

/// A heartbeat body from `src`: epoch 0, nothing refused, a power-on boot and no
/// readings. Tests change the field they are about.
fn beat_msg(src: Mac, counter: u32) -> HeartbeatMsg {
    HeartbeatMsg {
        capabilities: Capabilities::here(Board::Esp32c5),
        mac: src,
        counter,
        epoch: 0,
        wifi_refused: 0,
        ble_refused: 0,
        reset_cause: ResetCause::PowerOn,
        vdd: Vdd::NONE,
        die_temp: DieTemp::NONE,
        heap_free: 0,
        heap_used: 0,
        heap_high_water: 0,
        bus: NodeBus::default(),
    }
}

/// `msg` arriving from its node's slot, stamped `rx_us`.
fn beat(msg: HeartbeatMsg, rx_us: u32) -> Event {
    rx_at(msg.mac, UpType::Heartbeat, &msg.encode(), rx_us)
}

/// A heartbeat from a node. Almost every test below wants this one.
/// Reports epoch 0: nothing adopted, which is what every test not about
/// adoption wants said.
fn heartbeat(src: Mac, counter: u32) -> Event {
    beat(beat_msg(src, counter), 0)
}

/// A heartbeat reporting the epoch the node holds, for the tests about
/// adoption.
fn heartbeat_holding(src: Mac, counter: u32, epoch: u8) -> Event {
    beat(HeartbeatMsg { epoch, ..beat_msg(src, counter) }, 0)
}

fn beat_at(src: Mac, counter: u32, epoch: u8, capabilities: Capabilities, rx_us: u32) -> Event {
    beat(HeartbeatMsg { epoch, capabilities, ..beat_msg(src, counter) }, rx_us)
}

/// A heartbeat carrying the node's since-boot pending-buffer refusals, Wi-Fi then BLE.
fn heartbeat_refusing(src: Mac, counter: u32, wifi_refused: u16, ble_refused: u16) -> Event {
    beat(HeartbeatMsg { wifi_refused, ble_refused, ..beat_msg(src, counter) }, 0)
}

/// Make `src` known to the engine: one heartbeat, at the start, so its slot's row names it.
fn introduce(engine: &mut FleetEngine, clock: &Clock, src: Mac) {
    engine.handle(heartbeat(src, 1), clock.at(0));
}

/// A sighting batch carrying `records`, in order, under `seq`.
fn batch(seq: u16, records: &[SightingMsg<'_>]) -> Vec<u8> {
    let mut writer = SightingBatchWriter::new(seq);
    for msg in records {
        assert!(writer.push(msg), "test record fits");
    }
    writer.as_bytes().to_vec()
}

fn observation(src: Mac, bssid: &str, rssi: i8) -> Event {
    named_observation(src, bssid, rssi, b"example")
}

fn named_observation(src: Mac, bssid: &str, rssi: i8, ssid: &[u8]) -> Event {
    let mut raw = [0u8; 6];
    for (byte, hex) in raw.iter_mut().zip(bssid.split(':')) {
        *byte = u8::from_str_radix(hex, 16).expect("a hex octet");
    }
    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: raw,
        channel: 6,
        rssi,
        security: Security::Wpa2Psk,
        ssid,
        ext: &[],
    };
    sightings(src, &batch(1, &[msg]))
}

/// A node's update status from the last slot, stamped `rx_us`: a record the engine reads
/// nothing of, so it files nobody.
fn stray(rx_us: u32) -> Event {
    let status = UpdateStatus { session: 1, state: UpdateState::Idle, next_offset: 0 };
    let slot = Slot::from_u8(u8::try_from(MAX_SLOTS - 1).expect("fits")).expect("a slot");
    from_slot(slot, UpType::UpdateStatus.as_u8(), &status.encode(), rx_us)
}

pub(crate) fn connected() -> Event {
    connected_with_mac([0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24])
}

/// The link going down, for `reason`.
pub(crate) fn disconnected(reason: &str) -> Event {
    Event::Link(LinkEvent::Disconnected {
        reason: reason.to_owned(),
        cause: DisconnectCause::Other,
    })
}

/// A connect from a bridge at `mac`, for the tests about a bridge swap.
fn connected_with_mac(mac: Mac) -> Event {
    connected_board(mac, NodeBoard::NoCarrier)
}

/// A connect from a bridge whose nodes `board` carries.
fn connected_board(mac: Mac, node_board: NodeBoard) -> Event {
    Event::Link(LinkEvent::Connected(BridgeInfo {
        mac,
        fw_version: "0.1.0".to_owned(),
        // An ordinary connect. The engine draws no conclusions from these, but a
        // fixture that said otherwise would describe a fleet without a bridge.
        reset_cause: ResetCause::PowerOn,
        last_phase: LoopPhase::Unknown,
        uptime_ms: 1_000,
        node_board,
        radio: None,
        image: None,
        version: wartui_proto::link::BRIDGE_VERSION,
        trial: wartui_proto::link::Trial::Settled,
    }))
}

/// Connected, with one record in at bridge time 0, so the next record's stamp is
/// timed against it: a test about a host behind the bridge stamps its records ahead of
/// the host's clock. The record is a [`stray`], so it files nobody.
fn caught_up(engine: &mut FleetEngine, clock: &Clock) {
    engine.handle(connected(), clock.at(0));
    engine.handle(stray(0), clock.at(0));
}

fn counters(engine: &FleetEngine) -> Counters {
    engine.counters()
}

#[test]
fn engine_records_observation_when_sighting_arrives() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let batch = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));

    // A batch writes no node row: only a heartbeat does.
    assert_eq!(batch.records.len(), 1, "one observation");
    let Record::Observation(obs) = &batch.records[0] else { panic!("expected an observation") };
    assert_eq!(obs.bssid, [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
    assert_eq!(obs.rssi, -60);
    assert_eq!(obs.security, Security::Wpa2Psk);
    assert_eq!(obs.rx_at_ms, EPOCH_MS + 1000);
    assert_eq!(obs.origin, Origin::Node(slot_of(NODE)), "filed under the slot it came from");
    assert_eq!(counters(&engine).observations, 1);
}

#[test]
fn engine_counts_unique_addresses_once_per_kind_when_heard_repeatedly() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let sighting = |kind: RecordKind, n: u8| {
        let msg = SightingMsg {
            kind,
            bssid: [0x02, 0x00, 0x00, 0x00, u8::from(kind == RecordKind::Ble), n],
            channel: 6,
            rssi: -60,
            security: Security::Wpa2Psk,
            ssid: b"example",
            ext: &[],
        };
        sightings(NODE, &batch(1, &[msg]))
    };
    for round in 0..3 {
        for n in 0..30 {
            engine.handle(sighting(RecordKind::Wifi, n), clock.at(round));
        }
        for n in 0..7 {
            engine.handle(sighting(RecordKind::Ble, n), clock.at(round));
        }
    }

    // Within one rather than exact: two of these addresses sharing one of the estimator's
    // 16,384 registers reads one short, and whether any do depends on a hash the standard
    // library is free to change.
    let snapshot = engine.snapshot(clock.at(3), StoreStats::default());
    assert!(snapshot.unique_wifi_aps.abs_diff(30) <= 1, "{}", snapshot.unique_wifi_aps);
    assert!(snapshot.unique_ble_aps.abs_diff(7) <= 1, "{}", snapshot.unique_ble_aps);
    assert_eq!(counters(&engine).observations, 111, "every sighting still counts");
}

#[test]
fn engine_keeps_record_bytes_in_raw_body_when_sighting_recorded() {
    // If this decoder turns out to be wrong, the record as it arrived is what lets
    // the fix reach history rather than only what comes afterwards.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let batch = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));
    let Record::Observation(obs) = &batch.records[0] else { panic!("expected an observation") };

    // The record's own bytes, not the batch's shared header, which a re-parse
    // does not need. The whole batch is kept separately under `--record-raw`.
    let raw = obs.raw_body.as_deref().expect("a node's sighting keeps its bytes");
    let (decoded, consumed) = SightingMsg::decode_record(raw).expect("valid");
    assert_eq!(consumed, raw.len(), "nothing but this one record");
    assert_eq!(decoded.ssid, b"example");
}

/// An engine that never captures `HomeNet`.
fn excluding_home(clock: &Clock) -> FleetEngine {
    engine(
        EngineConfig {
            excluded_ssids: IndexSet::from([b"HomeNet".to_vec()]),
            // On, so a test sees whether a dropped sighting reaches it.
            tail_len: 4,
            ..Default::default()
        },
        clock,
    )
}

fn observations(batch: &ActionBatch) -> usize {
    batch.records.iter().filter(|record| matches!(record, Record::Observation(_))).count()
}

#[test]
fn engine_drops_wifi_sighting_when_ssid_is_excluded() {
    let clock = Clock::new();
    let mut engine = excluding_home(&clock);
    introduce(&mut engine, &clock, NODE);

    let batch =
        engine.handle(named_observation(NODE, "AA:BB:CC:DD:EE:FF", -60, b"HomeNet"), clock.at(1));

    assert!(batch.records.is_empty(), "nothing reaches the store");
    assert_eq!(node_at(&engine, NODE).last_seen_ms, clock.at(1).unix_ms, "the node is still heard");
    assert_eq!(counters(&engine).observations, 0);
    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert!(snapshot.tail.is_empty(), "nothing reaches the tail");
    assert_eq!(snapshot.unique_wifi_aps, 0);
    let bands = snapshot.unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (0, 0, 0));
    assert_eq!(snapshot.excluded_ssids, ["HomeNet"], "the modal sees what is in force");
}

#[test]
fn engine_keeps_sighting_when_ssid_differs_only_in_case() {
    let clock = Clock::new();
    let mut engine = excluding_home(&clock);
    introduce(&mut engine, &clock, NODE);

    let batch =
        engine.handle(named_observation(NODE, "AA:BB:CC:DD:EE:FF", -60, b"homenet"), clock.at(1));

    assert_eq!(observations(&batch), 1, "the match is exact");
    assert_eq!(counters(&engine).observations, 1);
}

#[test]
fn engine_keeps_ble_sighting_when_name_matches_excluded_ssid() {
    // A Bluetooth name is not an SSID, so the list never applies to one.
    let clock = Clock::new();
    let mut engine = excluding_home(&clock);
    introduce(&mut engine, &clock, NODE);
    let msg = SightingMsg {
        kind: RecordKind::Ble,
        bssid: [0x02, 0x00, 0x00, 0x00, 0x01, 0x01],
        channel: 6,
        rssi: -60,
        security: Security::Wpa2Psk,
        ssid: b"HomeNet",
        ext: &[],
    };

    let batch = engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));

    assert_eq!(observations(&batch), 1);
    assert_eq!(counters(&engine).observations, 1);
}

/// A BLE record as a node sends it: `name` as its SSID and `ext` as its trailer.
fn ble_record<'a>(name: &'a [u8], ext: &'a [u8]) -> SightingMsg<'a> {
    SightingMsg {
        kind: RecordKind::Ble,
        bssid: [0x02, 0x00, 0x00, 0x00, 0x01, 0x01],
        channel: 0,
        rssi: -60,
        security: Security::Ble,
        ssid: name,
        ext,
    }
}

#[test]
fn engine_records_ble_name_and_mfgr_id_when_record_carries_them() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    // Random, connectable, Apple's 0x004C.
    let msg = ble_record(b"Tag", &[0x03, 0x4C, 0x00]);

    let batch = engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));

    let Record::Observation(obs) = &batch.records[0] else { panic!("expected an observation") };
    assert_eq!(obs.kind, RecordKind::Ble);
    assert_eq!(obs.ssid, b"Tag", "the advertised name rides in the SSID");
    assert_eq!(obs.mfgr_id, Some(0x004C));
    assert_eq!(obs.rcoi, None);
}

#[test]
fn engine_records_ble_sighting_without_mfgr_id_when_trailer_does_not_decode() {
    // Two bytes is no trailer of this build: the identifier is not guessed at, and the
    // advertiser was still heard.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let msg = ble_record(b"Tag", &[0x4C, 0x00]);

    let batch = engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));

    let Record::Observation(obs) = &batch.records[0] else { panic!("expected an observation") };
    assert_eq!(obs.mfgr_id, None);
    assert_eq!(obs.ssid, b"Tag");
    assert_eq!(counters(&engine).ble_observations, 1);
}

/// A sighting of `kind` on `channel` from `bssid_tail`, named `ssid`.
fn sighting_on(kind: RecordKind, channel: u8, bssid_tail: u8, ssid: &[u8]) -> SightingMsg<'_> {
    SightingMsg {
        kind,
        bssid: [0x02, 0x00, 0x00, 0x00, 0x00, bssid_tail],
        channel,
        rssi: -60,
        security: Security::Wpa2Psk,
        ssid,
        ext: &[],
    }
}

#[test]
fn engine_counts_wifi_sightings_by_channel_when_batch_arrives() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let records = [
        sighting_on(RecordKind::Wifi, 6, 1, b"example"),
        sighting_on(RecordKind::Wifi, 36, 2, b"example"),
        sighting_on(RecordKind::Wifi, 36, 3, b"example"),
    ];

    engine.handle(sightings(NODE, &batch(1, &records)), clock.at(1));

    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    let mut expected = [0; NUM_SCAN_CHANNELS as usize];
    expected[5] = 1; // channel 6
    expected[14] = 2; // channel 36
    assert_eq!(snapshot.wifi_by_channel, expected);
    assert_eq!(snapshot.counters.wifi_observations, 3);
    assert_eq!(snapshot.counters.ble_observations, 0);
}

#[test]
fn engine_counts_wifi_address_once_per_band_when_heard_on_several_bands() {
    let clock = Clock::new();
    let mut fleet = engine(EngineConfig::default(), &clock);
    introduce(&mut fleet, &clock, NODE);
    let records = [
        sighting_on(RecordKind::Wifi, 6, 1, b"example"),
        sighting_on(RecordKind::Wifi, 36, 1, b"example"),
        sighting_on(RecordKind::Wifi, 200, 2, b"unknown"),
        sighting_on(RecordKind::Ble, 6, 3, b"tag"),
    ];

    fleet.handle(sightings(NODE, &batch(1, &records)), clock.at(1));

    let snapshot = fleet.snapshot(clock.at(1), StoreStats::default());
    let bands = snapshot.unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (1, 1, 0));
    assert_eq!(snapshot.unique_wifi_aps, 2, "the unknown-frequency AP still counts overall");
    assert_eq!(snapshot.counters.wifi_observations, 3);
    assert_eq!(snapshot.counters.ble_observations, 1);

    let next = engine(EngineConfig::default(), &clock);
    let snapshot = next.snapshot(clock.at(2), StoreStats::default());
    let bands = snapshot.unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (0, 0, 0));
}

#[test]
fn engine_counts_no_channel_when_sighting_is_ble() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let msg = sighting_on(RecordKind::Ble, 6, 1, b"example");

    engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));

    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert_eq!(snapshot.counters.observations, 1);
    assert_eq!(snapshot.counters.ble_observations, 1);
    assert_eq!(snapshot.counters.wifi_observations, 0);
    assert_eq!(snapshot.wifi_by_channel, [0; NUM_SCAN_CHANNELS as usize]);
}

#[test]
fn engine_sets_freq_mhz_when_node_reports_scan_table_channel() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let msg = sighting_on(RecordKind::Wifi, 36, 1, b"example");

    let batch = engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));

    assert_eq!(observed(&batch).freq_mhz, Some(5180));
}

#[test]
fn engine_leaves_freq_mhz_none_when_node_reports_channel_outside_scan_table() {
    // A channel number alone names no band, so one the scan table lacks gets no frequency. A BLE
    // sighting gets none whatever its channel byte says.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let records = [
        sighting_on(RecordKind::Wifi, 200, 1, b"example"),
        sighting_on(RecordKind::Wifi, 0, 2, b"example"),
        sighting_on(RecordKind::Ble, 6, 3, b"example"),
    ];

    let batch = engine.handle(sightings(NODE, &batch(1, &records)), clock.at(1));

    let freqs: Vec<_> = batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Observation(obs) => Some((obs.channel, obs.freq_mhz)),
            _ => None,
        })
        .collect();
    assert_eq!(freqs, [(200, None), (0, None), (6, None)]);
}

#[test]
fn engine_records_fleet_source_when_each_bridge_announces() {
    // The fleet's `source` row is sent at every connect, ahead of any sighting: the store may
    // drop a record or lose a batch, and its row keeps the first `first_seen`.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let first = engine.handle(connected(), clock.at(1));
    engine.handle(disconnected("unplugged"), clock.at(2));
    let second = engine.handle(connected(), clock.at(3));

    for (batch, at) in [(&first, 1), (&second, 3)] {
        let sources: Vec<_> = batch
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Source(seen) => Some(seen),
                _ => None,
            })
            .collect();
        assert_eq!(sources.len(), 1, "{sources:?}");
        let fleet = sources[0];
        assert_eq!(fleet.id, SourceId::FLEET);
        assert_eq!(fleet.kind, SourceKind::Fleet);
        assert_eq!(fleet.radio, None, "the fleet's nodes do both radios");
        assert_eq!(fleet.capabilities, "0.1.0", "the device's firmware version");
        assert_eq!(fleet.at_ms, clock.at(at).unix_ms);
        assert!(
            matches!(batch.records.first(), Some(Record::Bridge(_)))
                && matches!(batch.records.get(1), Some(Record::Source(_))),
            "the bridge's record, then the fleet's, ahead of any sighting: {:?}",
            batch.records
        );
    }
}

#[test]
fn engine_counts_no_channel_when_ssid_is_excluded() {
    let clock = Clock::new();
    let mut engine = excluding_home(&clock);
    introduce(&mut engine, &clock, NODE);
    let msg = sighting_on(RecordKind::Wifi, 6, 1, b"HomeNet");

    engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));

    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert_eq!(snapshot.counters.wifi_observations, 0);
    assert_eq!(snapshot.counters.ble_observations, 0);
    assert_eq!(snapshot.wifi_by_channel, [0; NUM_SCAN_CHANNELS as usize]);
}

#[test]
fn engine_drops_sighting_when_ssid_excluded_mid_run_by_command() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let before =
        engine.handle(named_observation(NODE, "AA:BB:CC:DD:EE:01", -60, b"HomeNet"), clock.at(1));
    assert_eq!(observations(&before), 1, "captured until excluded");

    engine.handle(
        Event::Command(Command::SetExcludedSsids { ssids: IndexSet::from([b"HomeNet".to_vec()]) }),
        clock.at(2),
    );
    let after =
        engine.handle(named_observation(NODE, "AA:BB:CC:DD:EE:02", -60, b"HomeNet"), clock.at(3));

    assert_eq!(observations(&after), 0);
    assert_eq!(counters(&engine).observations, 1, "only the sighting before the command");
}

#[test]
fn engine_records_each_observation_when_batch_arrives() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let msgs = [
        SightingMsg {
            kind: RecordKind::Wifi,
            bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01],
            channel: 6,
            rssi: -50,
            security: Security::Open,
            ssid: b"one",
            ext: &[],
        },
        SightingMsg {
            kind: RecordKind::Wifi,
            bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x02],
            channel: 6,
            rssi: -55,
            security: Security::Open,
            ssid: b"two",
            ext: &[],
        },
        SightingMsg {
            kind: RecordKind::Ble,
            bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x03],
            channel: 0,
            rssi: -60,
            security: Security::Ble,
            ssid: b"",
            ext: &[0x00],
        },
    ];
    let frame = batch(1, &msgs);
    let result = engine.handle(sightings(NODE, &frame), clock.at(1));

    // A batch writes no node row, only its observations.
    assert_eq!(result.records.len(), 3, "three observations");
    let observations: Vec<_> = result
        .records
        .iter()
        .map(|r| match r {
            Record::Observation(obs) => obs,
            other => panic!("expected an observation, got {other:?}"),
        })
        .collect();
    assert_eq!(observations.len(), 3);
    for (obs, msg) in observations.iter().zip(&msgs) {
        assert_eq!(obs.bssid, msg.bssid);
        // Each observation's raw_body is its own record, never the batch
        // around it.
        let raw = obs.raw_body.as_deref().expect("a node's sighting keeps its bytes");
        let (decoded, consumed) = SightingMsg::decode_record(raw).expect("valid");
        assert_eq!(consumed, raw.len());
        assert_eq!(decoded.bssid, msg.bssid);
    }
    assert_eq!(counters(&engine).observations, 3);
}

#[test]
fn engine_counts_batches_lost_when_seq_skips_two() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));
    engine.handle(sightings(NODE, &batch(4, &[msg])), clock.at(2));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(node.batches_lost, 2, "batches 2 and 3 never arrived");
    assert_eq!(counters(&engine).batches_lost, 2);
}

#[test]
fn engine_counts_no_loss_when_seq_repeats_with_new_bytes() {
    // A node whose send fails after all its tries even though the batch
    // arrived does not advance seq, so its next batch reuses the number with
    // new content rather than resending what already landed. Different bytes
    // at the same seq, so this is not the byte-identical copy case.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let other = SightingMsg { bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01], ..msg };
    engine.handle(sightings(NODE, &batch(1, &[msg])), clock.at(1));
    engine.handle(sightings(NODE, &batch(1, &[other])), clock.at(2));
    engine.handle(sightings(NODE, &batch(2, &[msg])), clock.at(3));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(node.batches_lost, 0, "a repeated seq with new bytes is not a gap");
    assert_eq!(counters(&engine).batches_lost, 0);
    assert_eq!(counters(&engine).duplicate_batches, 0, "different bytes, not a retransmission");
    assert_eq!(counters(&engine).observations, 3, "every batch's record is kept");
}

/// The `BatchGap` records in `batch`, in order.
fn gaps(batch: &ActionBatch) -> Vec<BatchGap> {
    batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::BatchGap(gap) => Some(*gap),
            _ => None,
        })
        .collect()
}

/// A one-record batch under `seq`, whose bytes differ with `bssid_tail` so no two
/// are mistaken for a retransmission.
fn seq_batch(seq: u16, bssid_tail: u8) -> Vec<u8> {
    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, bssid_tail],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    batch(seq, &[msg])
}

#[test]
fn engine_records_batch_gap_with_slot_when_seq_jumps() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    introduce(&mut engine, &clock, NODE);

    assert!(gaps(&engine.handle(sightings(NODE, &seq_batch(5, 1)), clock.at(1))).is_empty());
    let found = gaps(&engine.handle(sightings(NODE, &seq_batch(8, 2)), clock.at(2)));

    assert_eq!(
        found,
        vec![BatchGap {
            slot: slot_of(NODE),
            rx_at_ms: clock.at(2).unix_ms,
            after_seq: 5,
            seq: 8,
            lost: 2
        }]
    );
    assert_eq!(counters(&engine).batches_lost, 2, "the live count is unchanged");
}

#[test]
fn engine_ignores_batch_gap_when_previous_batch_replayed() {
    // A host behind the bridge reads batch 25 late. What the node sent between it and batch 84
    // went while the bridge's queue overflowed, and the bridge's own drop count covers that.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    introduce(&mut engine, &clock, NODE);

    let replayed = engine.handle(sightings_at(NODE, &seq_batch(25, 1), 1_000_000), clock.at_ms(10));
    // The host out-waits the bridge, so this one is live.
    let live = engine.handle(sightings_at(NODE, &seq_batch(84, 2), 1_500_000), clock.at_ms(1_010));

    assert!(gaps(&replayed).is_empty());
    assert!(gaps(&live).is_empty(), "the gap starts at a replayed batch");
    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(node.batches_lost, 0);
    assert_eq!(counters(&engine).batches_lost, 0);
    assert_eq!(node.last_seq, Some(84), "the baseline still moves");
}

#[test]
fn engine_counts_batch_gap_when_previous_batch_live() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    introduce(&mut engine, &clock, NODE);

    engine.handle(sightings_at(NODE, &seq_batch(25, 1), 1_000_000), clock.at_ms(10));
    engine.handle(sightings_at(NODE, &seq_batch(84, 2), 1_500_000), clock.at_ms(1_010));
    let found =
        gaps(&engine.handle(sightings_at(NODE, &seq_batch(87, 3), 2_000_000), clock.at_ms(1_510)));

    assert_eq!(found.len(), 1);
    assert_eq!((found[0].after_seq, found[0].seq, found[0].lost), (84, 87, 2));
    assert_eq!(counters(&engine).batches_lost, 2);
}

#[test]
fn engine_records_no_batch_gap_when_seq_repeats() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    engine.handle(sightings(NODE, &seq_batch(5, 1)), clock.at(1));
    let repeat = engine.handle(sightings(NODE, &seq_batch(5, 2)), clock.at(2));
    let next = engine.handle(sightings(NODE, &seq_batch(6, 3)), clock.at(3));

    assert!(gaps(&repeat).is_empty());
    assert!(gaps(&next).is_empty());
}

#[test]
fn engine_records_no_batch_gap_when_gap_reaches_uncounted_gap() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    introduce(&mut engine, &clock, NODE);

    engine.handle(sightings(NODE, &seq_batch(5, 1)), clock.at(1));
    // 1030 - 5 - 1 = 1024: the first gap the live count also refuses.
    let at_limit = engine.handle(sightings(NODE, &seq_batch(1030, 2)), clock.at(2));
    // Backwards, which wraps to a gap of 65534.
    let backwards = engine.handle(sightings(NODE, &seq_batch(1000, 3)), clock.at(3));

    assert!(gaps(&at_limit).is_empty());
    assert!(gaps(&backwards).is_empty());
    assert_eq!(counters(&engine).batches_lost, 0);
}

#[test]
fn engine_records_batch_gap_when_seq_wraps() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    introduce(&mut engine, &clock, NODE);

    engine.handle(sightings(NODE, &seq_batch(65535, 1)), clock.at(1));
    let found = gaps(&engine.handle(sightings(NODE, &seq_batch(1, 2)), clock.at(2)));

    assert_eq!(found.len(), 1);
    assert_eq!((found[0].after_seq, found[0].seq, found[0].lost), (65535, 1, 1), "0 was lost");
}

#[test]
fn engine_drops_batch_when_seq_and_bytes_repeat() {
    // The same batch forwarded twice inside the window: a copy, not a second
    // report.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let frame = batch(1, &[msg]);
    engine.handle(sightings_at(NODE, &frame, 0), clock.at(1));
    // A copy a few ms later by the bridge's own clock.
    engine.handle(sightings_at(NODE, &frame, 4_000), clock.at(2));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(counters(&engine).observations, 1, "the duplicate's record is not recorded twice");
    assert_eq!(counters(&engine).duplicate_batches, 1);
    assert_eq!(counters(&engine).batches_lost, 0);
    assert_eq!(node.duplicate_batches, 1);
    assert_eq!(
        node.last_seen_ms,
        EPOCH_MS + 2000,
        "the duplicate is still proof of life, so last_seen moves to its arrival"
    );
}

#[test]
fn engine_drops_batch_when_repeat_inside_window() {
    // The node saw no ack, so the bus resends the batch after its 1 s ack timeout.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let frame = batch(1, &[msg]);
    engine.handle(sightings_at(NODE, &frame, 0), clock.at(1));
    engine.handle(sightings_at(NODE, &frame, 1_000_000), clock.at(2));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(counters(&engine).observations, 1, "the duplicate's record is not recorded twice");
    assert_eq!(counters(&engine).duplicate_batches, 1);
    assert_eq!(counters(&engine).batches_lost, 0);
    assert_eq!(node.duplicate_batches, 1);
}

#[test]
fn engine_drops_batch_when_repeat_inside_window_of_last_copy() {
    // Three tries: each copy is inside the window of the one before, though the third is past
    // the first's.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let frame = batch(1, &[msg]);
    engine.handle(sightings_at(NODE, &frame, 0), clock.at(1));
    engine.handle(sightings_at(NODE, &frame, 1_500_000), clock.at(2));
    engine.handle(sightings_at(NODE, &frame, 3_000_000), clock.at(3));

    assert_eq!(counters(&engine).observations, 1, "only the first copy is recorded");
    assert_eq!(counters(&engine).duplicate_batches, 2);
}

#[test]
fn engine_records_batch_when_repeat_after_window() {
    // The node sent batch 1 and the bridge received it, but every ack was
    // lost, so the node gave up and left `seq` at 1. The same addresses are
    // due again and go out under that seq in its next batch; heard at the
    // same RSSI, the bytes are identical too. Past the window this is a later
    // sighting, not a copy, and is recorded.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let frame = batch(1, &[msg]);
    engine.handle(sightings_at(NODE, &frame, 0), clock.at(1));
    // The window is 2 s, compared with a strict `<`.
    engine.handle(sightings_at(NODE, &frame, 2_000_000), clock.at(2));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(counters(&engine).observations, 2, "both batches are recorded");
    assert_eq!(counters(&engine).duplicate_batches, 0);
    assert_eq!(node.duplicate_batches, 0);
}

#[test]
fn engine_records_raw_frame_when_batch_duplicate() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig { record_raw: true, ..Default::default() }, &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let frame = batch(1, &[msg]);
    engine.handle(sightings(NODE, &frame), clock.at(1));
    let second = engine.handle(sightings(NODE, &frame), clock.at(2));

    assert!(
        second.records.iter().any(|r| matches!(r, Record::Raw(_))),
        "a duplicate is still a record the device forwarded, kept under --record-raw"
    );
}

#[test]
fn engine_resets_seq_baseline_when_node_reboots() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    engine.handle(heartbeat(NODE, 5), clock.at(1));
    engine.handle(sightings(NODE, &batch(10, &[msg])), clock.at(2));

    // The node reboots: its heartbeat counter goes back to a boot value, and
    // its batch counter along with it.
    engine.handle(heartbeat(NODE, 1), clock.at(3));
    engine.handle(sightings(NODE, &batch(0, &[msg])), clock.at(4));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(node.batches_lost, 0, "the gap across a reboot is history, not a loss");
    assert_eq!(node.last_seq, Some(0));
}

#[test]
fn engine_records_batch_when_it_repeats_after_reboot() {
    // A reboot clears last_seq, so a batch that happens to repeat the
    // pre-reboot seq and bytes is a fresh observation rather than a
    // retransmission of what came before the boot.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    engine.handle(heartbeat(NODE, 5), clock.at(1));
    engine.handle(sightings(NODE, &batch(3, &[msg])), clock.at(2));

    // The node reboots: its heartbeat counter goes back to a boot value.
    engine.handle(heartbeat(NODE, 1), clock.at(3));
    // Same seq, same bytes as the batch before the reboot.
    engine.handle(sightings(NODE, &batch(3, &[msg])), clock.at(4));

    assert_eq!(counters(&engine).duplicate_batches, 0, "a reboot clears the baseline");
    assert_eq!(counters(&engine).observations, 2, "both batches are recorded");
}

#[test]
fn engine_increments_reboot_counter_when_heartbeat_counter_decreases() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(heartbeat(NODE, 174), clock.at(1));
    engine.handle(heartbeat(NODE, 175), clock.at(2));
    assert_eq!(engine.nodes().next().expect("a node").reboots, 0);

    engine.handle(heartbeat(NODE, 2), clock.at(3));

    let node = engine.nodes().next().expect("a node");
    assert_eq!(node.reboots, 1);
    assert_eq!(node.counter, Some(2), "the new counter is adopted, not rejected");
}

#[test]
fn engine_ignores_refusals_when_first_heartbeat_of_session() {
    // What a node refused before this capture started is not this capture's.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(heartbeat_refusing(NODE, 10, 500, 70), clock.at(1));

    assert_eq!((counters(&engine).wifi_refused, counters(&engine).ble_refused), (0, 0));
}

#[test]
fn engine_sums_refusals_across_nodes_when_heartbeats_advance() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(heartbeat_refusing(NODE, 10, 100, 0), clock.at(1));
    engine.handle(heartbeat_refusing(OTHER, 20, 7, 0), clock.at(1));
    engine.handle(heartbeat_refusing(NODE, 11, 103, 0), clock.at(2));
    engine.handle(heartbeat_refusing(OTHER, 21, 12, 0), clock.at(2));
    engine.handle(heartbeat_refusing(NODE, 12, 104, 0), clock.at(3));

    assert_eq!(counters(&engine).wifi_refused, 3 + 5 + 1);
}

#[test]
fn engine_keeps_wifi_and_ble_refusals_apart_when_both_advance() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(heartbeat_refusing(NODE, 10, 100, 40), clock.at(1));
    engine.handle(heartbeat_refusing(NODE, 11, 102, 49), clock.at(2));

    assert_eq!(counters(&engine).wifi_refused, 2);
    assert_eq!(counters(&engine).ble_refused, 9);
}

#[test]
fn engine_counts_since_boot_refusals_when_node_reboots() {
    // A reboot restarts the node's count at 0, so everything it carries after
    // one was refused this session.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(heartbeat_refusing(NODE, 174, 100, 40), clock.at(1));
    engine.handle(heartbeat_refusing(NODE, 175, 110, 41), clock.at(2));
    engine.handle(heartbeat_refusing(NODE, 2, 6, 1), clock.at(3));
    engine.handle(heartbeat_refusing(NODE, 3, 8, 1), clock.at(4));

    assert_eq!(engine.nodes().next().expect("a node").reboots, 1);
    assert_eq!(counters(&engine).wifi_refused, 10 + 6 + 2);
    assert_eq!(counters(&engine).ble_refused, 1 + 1);
}

#[test]
fn engine_reads_restart_when_refusals_fall_without_reboot() {
    // Heard soon after boot, then rebooted out of range and heard again at a
    // higher counter: neither the counter nor the epoch shows the reboot, but a
    // since-boot count that falls does.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(heartbeat_refusing(NODE, 3, 40, 9), clock.at(1));
    engine.handle(heartbeat_refusing(NODE, 10, 2, 1), clock.at(2));

    assert_eq!(counters(&engine).wifi_refused, 2);
    assert_eq!(counters(&engine).ble_refused, 1);
    assert_eq!(
        engine.nodes().next().expect("a node").reboots,
        0,
        "refusals are not the reboot detector"
    );
}

#[test]
fn engine_undercounts_refusals_when_count_wraps() {
    // A wrap looks like a restart, so the refusals between the last count and the
    // wrap are lost. That is at most one heartbeat's worth once every 65536
    // refusals, where reading a missed reboot as a wrap would add ~65000.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(heartbeat_refusing(NODE, 10, u16::MAX - 1, u16::MAX), clock.at(1));
    engine.handle(heartbeat_refusing(NODE, 11, 3, 0), clock.at(2));

    assert_eq!(counters(&engine).wifi_refused, 3);
    assert_eq!(counters(&engine).ble_refused, 0);
}

#[test]
fn engine_keeps_node_seen_but_not_alive_when_only_sightings_arrive() {
    // Two questions: is this node there, and can it still be given a range.
    let clock = Clock::new();
    let config = EngineConfig { topology_timeout: Duration::from_secs(60), ..Default::default() };
    let mut engine = engine(config, &clock);

    engine.handle(heartbeat(NODE, 1), clock.at(1));
    for second in 2..120 {
        engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(second));
    }

    let now = clock.at(120);
    let node = engine.nodes().next().expect("a node").clone();
    assert_eq!(node.last_seen_ms, EPOCH_MS + 119_000, "still being heard");
    assert!(!engine.is_alive(&node, now), "but not heartbeating, so not assignable");

    engine.handle(heartbeat(NODE, 2), clock.at(121));
    let node = engine.nodes().next().expect("a node").clone();
    assert!(engine.is_alive(&node, clock.at(122)));
}

#[test]
fn engine_counts_undecodable_and_records_nothing_when_truncated() {
    // A batch that arrives short is not an observation of anything.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Wpa2Psk,
        ssid: b"example",
        ext: &[],
    };
    let body = batch(1, &[msg]);
    let batch = engine.handle(sightings(NODE, &body[..body.len() - 1]), clock.at(1));

    assert_eq!(counters(&engine).undecodable, 1);
    assert_eq!(counters(&engine).observations, 0);
    assert!(batch.records.is_empty(), "and nothing was recorded at all");
}

#[test]
fn engine_counts_undecodable_when_record_type_unknown() {
    // A type byte this build has no name for, from a slot a heartbeat named: counted, and
    // nothing filed or recorded for it.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let before = counters(&engine);

    let batch = engine.handle(from_slot(slot_of(NODE), 0x7F, b"", 0), clock.at(1));

    assert_eq!(counters(&engine).undecodable, 1);
    assert_eq!(counters(&engine).frames, before.frames + 1, "still a record the device forwarded");
    assert_eq!(counters(&engine).heartbeats, before.heartbeats);
    assert!(batch.is_empty(), "nothing recorded and nothing sent");
    assert_eq!(engine.nodes().count(), 1, "the node is the one its heartbeat filed");
}

#[test]
fn engine_records_reset_cause_when_node_restarts() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 175), clock.at(1));

    // The counter falling is the restart; the cause is what the new boot says it was.
    let msg = HeartbeatMsg { reset_cause: ResetCause::Brownout, ..beat_msg(NODE, 2) };
    let batch = engine.handle(beat(msg, 0), clock.at(2));

    let beats: Vec<(Slot, ResetCause)> = batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::Heartbeat(h) => Some((h.slot, h.reset_cause)),
            _ => None,
        })
        .collect();
    assert_eq!(beats, [(slot_of(NODE), ResetCause::Brownout)]);
    assert_eq!(engine.nodes().next().expect("one node").reboots, 1);
}

/// A heartbeat carrying the given health readings.
fn heartbeat_reading(src: Mac, counter: u32, vdd: Vdd, die_temp: DieTemp) -> Event {
    beat(HeartbeatMsg { vdd, die_temp, ..beat_msg(src, counter) }, 0)
}

/// The health readings each heartbeat record in `batch` carries.
fn recorded_health(batch: &wartui_core::ActionBatch) -> Vec<(Option<u16>, Option<i16>)> {
    batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::Heartbeat(h) => Some((h.vdd_mv, h.die_temp_c)),
            _ => None,
        })
        .collect()
}

#[test]
fn engine_records_health_readings_when_heartbeat_carries_them() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let batch = engine
        .handle(heartbeat_reading(NODE, 1, Vdd::from_mv(3304), DieTemp::from_c(41)), clock.at(1));

    assert_eq!(recorded_health(&batch), [(Some(3304), Some(41))]);
    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!((node.vdd, node.die_temp), (Vdd::from_mv(3304), DieTemp::from_c(41)));
}

#[test]
fn engine_clears_health_readings_when_later_heartbeat_carries_none() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat_reading(NODE, 1, Vdd::from_mv(3304), DieTemp::from_c(41)), clock.at(1));
    // A failed read is not the last good one: the node state shows what was sent.
    let batch = engine.handle(heartbeat_reading(NODE, 2, Vdd::NONE, DieTemp::NONE), clock.at(2));

    assert_eq!(recorded_health(&batch), [(None, None)]);
    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!((node.vdd, node.die_temp), (Vdd::NONE, DieTemp::NONE));
}

/// Whether `NODE` shows a supply drop after heartbeats carrying each of `readings`, in millivolts.
/// A reading of 0 is a failed read.
fn supply_dropped_after(readings: &[u16]) -> bool {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    for (i, &mv) in readings.iter().enumerate() {
        let n = u32::try_from(i).expect("a short list") + 1;
        let beat = heartbeat_reading(NODE, n, Vdd::from_mv(mv), DieTemp::NONE);
        engine.handle(beat, clock.at(u64::from(n)));
    }
    engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node").supply_dropped()
}

#[test]
fn engine_shows_no_supply_drop_when_low_first_reading_stays_put() {
    assert!(!supply_dropped_after(&[2920, 2920, 2920]));
}

#[test]
fn engine_shows_no_supply_drop_when_fall_is_just_under_threshold() {
    // 144 mV, the last whole step short of 150.
    assert!(!supply_dropped_after(&[3304, 3160]));
}

#[test]
fn engine_shows_supply_drop_when_fall_reaches_threshold() {
    // 156 mV, the first whole step past 150. `engine::node`'s unit tests cover exactly 150.
    assert!(supply_dropped_after(&[3304, 3148]));
}

#[test]
fn engine_clears_supply_drop_when_reading_recovers() {
    assert!(!supply_dropped_after(&[3304, 3148, 3304]));
}

#[test]
fn engine_keeps_supply_baseline_when_node_restarts() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat_reading(NODE, 100, Vdd::from_mv(3304), DieTemp::NONE), clock.at(1));
    // The counter falls, so this is a restart, and its low reading still compares with the first.
    engine.handle(heartbeat_reading(NODE, 1, Vdd::from_mv(3148), DieTemp::NONE), clock.at(2));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(node.reboots, 1);
    assert_eq!(node.vdd_baseline, Vdd::from_mv(3304));
    assert!(node.supply_dropped());
}

#[test]
fn engine_skips_missing_reading_when_setting_supply_baseline() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat_reading(NODE, 1, Vdd::NONE, DieTemp::NONE), clock.at(1));
    engine.handle(heartbeat_reading(NODE, 2, Vdd::from_mv(3148), DieTemp::NONE), clock.at(2));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert_eq!(node.vdd_baseline, Vdd::from_mv(3148));
    assert!(!node.supply_dropped());
}

#[test]
fn engine_shows_no_supply_drop_when_latest_reading_is_missing() {
    assert!(!supply_dropped_after(&[3304, 0]));
}

/// What a node a minor version behind this build announces.
fn outdated_capabilities() -> Capabilities {
    let version = minor_behind(NODE_VERSION);
    Capabilities { version, ..Capabilities::here(Board::Esp32c5) }
}

/// What a node of this build announces once it has turned its radio off.
fn radio_off_capabilities() -> Capabilities {
    Capabilities { radio_off: true, ..Capabilities::here(Board::Esp32c5) }
}

/// What a node a minor version ahead of this build announces.
fn ahead_capabilities() -> Capabilities {
    let minor = NODE_VERSION.minor.checked_add(1).expect("a minor after this one");
    Capabilities {
        version: Version { minor, ..NODE_VERSION },
        ..Capabilities::here(Board::Esp32c5)
    }
}

#[test]
fn engine_files_node_as_unassignable_when_heartbeat_names_another_minor() {
    // Exactly this build's length, but a minor version may move fields without resizing
    // the body, so only the prefix and the MAC are believed.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    let batch = engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 0), clock.at(1));

    assert!(batch.urgent.is_empty(), "nothing is sent to a node that needs an update");
    assert_eq!(counters(&engine).incompatible, 0, "a named node, not an anonymous record");
    assert_eq!(counters(&engine).heartbeats, 0);
    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node is filed");
    assert_eq!(node.capabilities, Some(outdated_capabilities()));
    assert!(!engine.is_assignable(node, clock.at(1)));
    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert_eq!(snapshot.nodes.len(), 1, "shown in the fleet table");
    assert!(!snapshot.nodes[0].assignable);
}

#[test]
fn engine_files_node_from_prefix_when_heartbeat_of_another_minor_has_another_length() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let caps = outdated_capabilities();
    // Shorter than this build's, but long enough for the prefix and the MAC.
    let mut body = beat_body(NODE, caps);
    body.truncate(14);
    let batch = engine.handle(rx(NODE, UpType::Heartbeat, &body), clock.at(1));

    assert_eq!(counters(&engine).incompatible, 0);
    assert_eq!(counters(&engine).undecodable, 0);
    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node is filed");
    assert_eq!(node.capabilities, Some(caps));
    assert_eq!(node.mac, Some(NODE), "the board an update reaches");
    assert!(!engine.is_assignable(node, clock.at(1)));
    let filed = batch.records.iter().find_map(|record| match record {
        Record::Node(seen) => Some(seen.capabilities.clone()),
        _ => None,
    });
    assert_eq!(filed, Some(caps.to_string()), "the store names its version");
}

#[test]
fn engine_counts_incompatible_when_heartbeat_of_this_minor_has_another_length() {
    // A node on this minor that sends the wrong length is a bug, not an older node.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let mut body = beat_body(NODE, Capabilities::here(Board::Esp32c5));
    body.push(0);
    engine.handle(rx(NODE, UpType::Heartbeat, &body), clock.at(1));

    assert_eq!(counters(&engine).incompatible, 1);
    assert_eq!(engine.nodes().count(), 0);
}

#[test]
fn engine_assigns_node_when_its_patch_differs() {
    // A patch never changes the wire, so a node on another patch is driven as usual.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let version = Version { patch: NODE_VERSION.patch.wrapping_add(3), ..NODE_VERSION };
    let caps = Capabilities { version, ..Capabilities::here(Board::Esp32c5) };
    engine.handle(beat_at(NODE, 1, 0, caps, 0), clock.at(1));

    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node");
    assert!(engine.is_assignable(node, clock.at(1)));
}

#[test]
fn engine_files_node_as_unassignable_when_heartbeat_names_a_newer_minor() {
    // The host is the one behind, but the node's layout is still not this build's.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    let batch = engine.handle(beat_at(NODE, 1, 0, ahead_capabilities(), 0), clock.at(1));

    assert!(batch.urgent.is_empty());
    assert_eq!(counters(&engine).incompatible, 0);
    let node = engine.nodes().find(|n| n.slot == slot_of(NODE)).expect("the node is filed");
    assert_eq!(node.capabilities, Some(ahead_capabilities()));
    assert!(!engine.is_assignable(node, clock.at(1)));
}

#[test]
fn engine_files_node_as_unassignable_when_its_radio_is_off() {
    // Its heartbeats are this build's and are read whole; only a share is out of its reach.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(beat_at(NODE, 1, 0, radio_off_capabilities(), 0), clock.at(1));

    let node = node_at(&engine, NODE);
    assert_eq!((node.capabilities, node.counter), (Some(radio_off_capabilities()), Some(1)));
    assert!(engine.is_alive(node, clock.at(1)));
    assert!(!engine.is_assignable(node, clock.at(1)));
    assert_eq!(counters(&engine).heartbeats, 1);

    // Restarted, with its radio on.
    engine.handle(heartbeat(NODE, 2), clock.at(2));
    assert!(engine.is_assignable(node_at(&engine, NODE), clock.at(2)));
}

#[test]
fn engine_drops_sightings_when_node_runs_another_minor() {
    // It may still hold an assignment from a build that could drive it, and its batches are
    // not this build's layout even when they parse.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 0), clock.at(1));
    let batch = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(2));

    assert_eq!(observations(&batch), 0, "nothing reaches the store");
    assert_eq!(counters(&engine).observations, 0);
    assert_eq!(counters(&engine).incompatible, 1);

    engine.handle(beat_at(OTHER, 1, 0, ahead_capabilities(), 0), clock.at(3));
    engine.handle(observation(OTHER, "AA:BB:CC:DD:EE:FF", -60), clock.at(4));
    assert_eq!(counters(&engine).observations, 0);
    assert_eq!(counters(&engine).incompatible, 2);
}

/// The observation records in `batch`.
fn observation_records(batch: &ActionBatch) -> Vec<&wartui_core::record::Observation> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Observation(observation) => Some(observation),
            _ => None,
        })
        .collect()
}

/// The engine's row for `mac`'s slot.
fn node_at(engine: &FleetEngine, mac: Mac) -> &NodeState {
    engine.nodes().find(|node| node.slot == slot_of(mac)).expect("the slot's row")
}

#[test]
fn engine_records_sightings_when_slot_has_not_heartbeated() {
    // A batch carries its slot, so it is filed on arrival. Nodes report their whole neighborhood
    // within a second of a start and heartbeat seconds later, and the bridge has acknowledged
    // every batch, so one dropped here is never sent again.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let batch = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));

    let records = observation_records(&batch);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].origin, Origin::Node(slot_of(NODE)));
    assert_eq!(counters(&engine).observations, 1);
    let node = node_at(&engine, NODE);
    assert_eq!((node.mac, node.heartbeats, node.observations), (None, 0, 1));
}

#[test]
fn engine_records_no_node_row_when_only_sightings_arrive() {
    // A `node` row pairs a slot with a board, and only a heartbeat names the board.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let first = engine.handle(sightings(NODE, &seq_batch(1, 1)), clock.at(1));
    let second = engine.handle(sightings(NODE, &seq_batch(2, 2)), clock.at(2));

    for batch in [first, second] {
        assert_eq!(batch.records.len(), 1, "{:?}", batch.records);
        assert!(matches!(batch.records[0], Record::Observation(_)));
    }
}

#[test]
fn engine_records_node_row_when_slot_heartbeats() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));

    let batch = engine.handle(heartbeat(NODE, 1), clock.at(2));

    // The node row first, then the heartbeat. `first_seen` is the slot's first record, the batch.
    assert_eq!(batch.records.len(), 2);
    assert_eq!(
        batch.records[0],
        Record::Node(NodeSeen {
            slot: slot_of(NODE),
            mac: NODE,
            first_seen_ms: clock.at(1).unix_ms,
            last_seen_ms: clock.at(2).unix_ms,
            capabilities: Capabilities::here(Board::Esp32c5).to_string(),
        })
    );
    assert!(matches!(batch.records[1], Record::Heartbeat(_)));
}

#[test]
fn engine_records_node_row_when_outdated_node_heartbeats() {
    // No `heartbeat` row is written for a board on another minor, so its `node` row is the only
    // stored trace of it.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let batch = engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 0), clock.at(1));

    assert_eq!(
        batch.records,
        [Record::Node(NodeSeen {
            slot: slot_of(NODE),
            mac: NODE,
            first_seen_ms: clock.at(1).unix_ms,
            last_seen_ms: clock.at(1).unix_ms,
            capabilities: outdated_capabilities().to_string(),
        })]
    );
}

#[test]
fn engine_keeps_counts_when_first_heartbeat_names_slot_mac() {
    // The first heartbeat names the board whose batches came before it, so the row keeps all it
    // gathered: one row, its counts and its sequence.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(sightings(NODE, &seq_batch(1, 1)), clock.at(1));
    engine.handle(sightings(NODE, &seq_batch(2, 2)), clock.at(1));
    assert!(!engine.is_assignable(node_at(&engine, NODE), clock.at(1)), "not said what it is");

    engine.handle(heartbeat(NODE, 1), clock.at(2));

    assert_eq!(engine.nodes().count(), 1, "one row, not two");
    let node = node_at(&engine, NODE);
    assert_eq!(node.mac, Some(NODE));
    assert_eq!((node.heartbeats, node.observations, node.last_seq), (1, 2, Some(2)));
    assert_eq!(node.first_seen_ms, clock.at(1).unix_ms);
    assert!(engine.is_assignable(node, clock.at(2)));
    // The sequence carries on from the batches before the heartbeat.
    engine.handle(sightings(NODE, &seq_batch(5, 3)), clock.at(3));
    assert_eq!(counters(&engine).batches_lost, 2);
}

#[test]
fn engine_starts_slot_afresh_when_heartbeat_names_another_mac() {
    // Nodes do not move while powered, so another MAC from a slot is another board after a
    // carrier power cycle. Nothing of the board before carries over, and its first heartbeat is
    // a join: its lower counter is no restart, and its refusals are a baseline.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    let slot = slot_of(NODE);
    engine.handle(heartbeat_refusing(NODE, 5, 3, 0), clock.at(1));
    engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));

    let swapped = HeartbeatMsg { wifi_refused: 7, ..beat_msg(OTHER, 1) };
    engine.handle(from_slot(slot, UpType::Heartbeat.as_u8(), &swapped.encode(), 0), clock.at(2));

    assert_eq!(engine.nodes().count(), 1, "one row for the slot");
    let node = node_at(&engine, NODE);
    assert_eq!(node.mac, Some(OTHER));
    assert_eq!((node.heartbeats, node.observations, node.reboots), (1, 0, 0));
    assert_eq!((node.counter, node.last_seq), (Some(1), None));
    assert_eq!(node.first_seen_ms, clock.at(2).unix_ms);
    let c = counters(&engine);
    assert_eq!(
        (c.heartbeats, c.observations, c.wifi_refused),
        (2, 1, 0),
        "engine-wide counts stand"
    );
}

#[test]
fn engine_records_batch_when_another_board_in_slot_repeats_it() {
    // Another board's batch is no resend of the last board's, though its `seq` and bytes match and
    // it comes inside the duplicate window.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let frame = seq_batch(3, 1);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(sightings_at(NODE, &frame, 0), clock.at(1));

    let swapped = beat_msg(OTHER, 1).encode();
    engine.handle(from_slot(slot_of(NODE), UpType::Heartbeat.as_u8(), &swapped, 0), clock.at(2));
    engine.handle(sightings_at(NODE, &frame, 1_000_000), clock.at(2));

    let node = node_at(&engine, NODE);
    assert_eq!(node.mac, Some(OTHER));
    assert_eq!((node.observations, node.duplicate_batches), (1, 0));
    assert_eq!(counters(&engine).duplicate_batches, 0);
    assert_eq!(counters(&engine).observations, 2, "both batches are recorded");

    // The new board's own resend is still one.
    engine.handle(sightings_at(NODE, &frame, 1_500_000), clock.at(2));
    assert_eq!(counters(&engine).duplicate_batches, 1);
    assert_eq!(counters(&engine).observations, 2);
}

#[test]
fn engine_starts_slot_afresh_when_outdated_heartbeat_names_another_mac() {
    // Another board, on another minor: the row is its, not drivable, and not the board's before.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let slot = slot_of(NODE);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    assert!(engine.is_assignable(node_at(&engine, NODE), clock.at(1)));

    let body = beat_body(OTHER, outdated_capabilities());
    engine.handle(from_slot(slot, UpType::Heartbeat.as_u8(), &body, 0), clock.at(2));

    assert_eq!(engine.nodes().count(), 1);
    let node = node_at(&engine, NODE);
    assert_eq!(node.mac, Some(OTHER));
    assert_eq!(node.capabilities, Some(outdated_capabilities()));
    assert_eq!((node.heartbeats, node.last_heartbeat), (1, None));
    assert!(!engine.is_alive(node, clock.at(2)), "an outdated heartbeat is no liveness");
    assert!(!engine.is_assignable(node, clock.at(2)));
}

#[test]
fn engine_marks_node_starting_when_unannounced_inside_two_beats() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(0));

    let last_ms = 2 * u64::from(ASSIGNED_BEAT_MS) - 1;
    assert!(view_of(&engine, NODE, clock.at_ms(last_ms)).starting);
}

#[test]
fn engine_stops_marking_node_starting_when_unannounced_past_two_beats() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(0));

    assert!(!view_of(&engine, NODE, clock.at_ms(2 * u64::from(ASSIGNED_BEAT_MS))).starting);
}

#[test]
fn engine_orders_snapshot_by_slot_when_mac_order_disagrees() {
    // The table follows the carrier: slots in bus order, whatever the boards' MACs.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let lowest: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x80];
    let (a1, a3, b1) =
        (Slot::new(0, 0).expect("A1"), Slot::new(0, 2).expect("A3"), Slot::new(1, 0).expect("B1"));
    let beat_from = |slot: Slot, mac: Mac| {
        from_slot(slot, UpType::Heartbeat.as_u8(), &beat_msg(mac, 1).encode(), 0)
    };
    engine.handle(beat_from(b1, lowest), clock.at(1));
    engine.handle(beat_from(a3, NODE), clock.at(1));
    engine.handle(beat_from(a1, OTHER), clock.at(1));

    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    let order: Vec<(Slot, Option<Mac>)> =
        snapshot.nodes.iter().map(|n| (n.state.slot, n.state.mac)).collect();
    assert_eq!(order, [(a1, Some(OTHER)), (a3, Some(NODE)), (b1, Some(lowest))]);
}

#[test]
fn engine_snapshot_counts_undrivable_nodes_when_heard_inside_topology_timeout() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 0), clock.at(1));
    engine.handle(beat_at(OTHER, 1, 0, ahead_capabilities(), 0), clock.at(1));
    engine.handle(heartbeat(THIRD, 1), clock.at(1));

    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert_eq!((snapshot.needs_update, snapshot.host_behind, snapshot.alive), (1, 1, 1));

    // Gone quiet, they stop counting, as a silent node stops being alive.
    let later = engine.snapshot(clock.at(120), StoreStats::default());
    assert_eq!((later.needs_update, later.host_behind), (0, 0));
}

/// A heartbeat body from `src` carrying `capabilities`, otherwise empty.
fn beat_body(src: Mac, capabilities: Capabilities) -> Vec<u8> {
    HeartbeatMsg { capabilities, ..beat_msg(src, 1) }.encode().to_vec()
}

#[test]
fn engine_ignores_update_status_when_node_reports_one() {
    // A node's update status answers an update session, which `run` never holds.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);
    let before = counters(&engine);

    let status = UpdateStatus { session: 1, state: UpdateState::Idle, next_offset: 0 }.encode();
    let batch = engine.handle(rx(NODE, UpType::UpdateStatus, &status), clock.at(1));

    let c = counters(&engine);
    assert_eq!((c.undecodable, c.incompatible), (0, 0));
    assert_eq!(c.heartbeats, before.heartbeats);
    assert!(batch.is_empty());
}

#[test]
fn engine_records_bridge_when_connected() {
    // The capture row is written before any bridge has announced.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let batch = engine.handle(connected(), clock.at(1));

    let Some(Record::Bridge(bridge)) = batch.records.first() else {
        panic!("expected a device record, got {:?}", batch.records)
    };
    assert_eq!(bridge.mac, [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24]);
    assert_eq!(bridge.fw_version, "0.1.0");
}

#[test]
fn engine_polls_bridge_when_connected_and_each_interval() {
    let clock = Clock::new();
    let config = EngineConfig { status_interval: Duration::from_secs(5), ..Default::default() };
    let mut engine = engine(config, &clock);

    let batch = engine.handle(connected(), clock.at(1));
    assert_eq!(batch.bulk, vec![HostToBridge::GetStatus]);

    // Not again straight away: the interval starts from the connect.
    assert!(engine.handle(Event::Tick, clock.at(3)).bulk.is_empty());
    assert_eq!(engine.handle(Event::Tick, clock.at(6)).bulk, vec![HostToBridge::GetStatus]);
}

/// A chain of `tiers` at the default age limit.
fn chain(tiers: Vec<Tier>) -> PositionChain {
    PositionChain::new(tiers, DEFAULT_MAX_AGE)
}

/// A config whose chain holds both receivers, the bridge's and the host's, in the order
/// `wartui run` builds them.
fn config_with_receivers(bridge: &Gps, host: &Gps) -> EngineConfig {
    let tiers = if host.is_pinned() {
        vec![Tier::receiver(host.clone()), Tier::receiver(bridge.clone())]
    } else {
        let searched = Tier::receiver(host.clone()).standing_down(StandDown::WhileAboveTalks);
        vec![Tier::receiver(bridge.clone()), searched]
    };
    EngineConfig { position: chain(tiers), ..Default::default() }
}

/// The rate writes in `batch`.
fn gps_writes(batch: &ActionBatch) -> Vec<Vec<u8>> {
    batch
        .bulk
        .iter()
        .filter_map(|cmd| match cmd {
            HostToBridge::GpsWrite { bytes } => Some(bytes.to_vec()),
            _ => None,
        })
        .collect()
}

#[test]
fn engine_writes_gps_rate_on_every_poll_when_bridge_is_connected() {
    let clock = Clock::new();
    let config = EngineConfig {
        gps_rate_hz: 2,
        ..config_with_receivers(&Gps::bridged(DEFAULT_MAX_AGE), &Gps::detached())
    };
    let mut engine = engine(config, &clock);
    // The sky sentences start off: only the GPS view reads them.
    assert_eq!(gps_writes(&engine.handle(connected(), clock.at(1))), [valset_rate(2, false)]);
    // The next poll repeats it: a dropped write has nothing else behind it.
    assert_eq!(gps_writes(&engine.handle(Event::Tick, clock.at(7))), [valset_rate(2, false)]);
}

/// An engine connected at second 1 to a bridge whose receiver is in the chain.
fn engine_with_bridge_gps(clock: &Clock) -> FleetEngine {
    let mut engine =
        engine(config_with_receivers(&Gps::bridged(DEFAULT_MAX_AGE), &Gps::detached()), clock);
    engine.handle(connected(), clock.at(1));
    engine
}

#[test]
fn engine_writes_gps_sky_at_once_when_command_sets_it() {
    let clock = Clock::new();
    let mut engine = engine_with_bridge_gps(&clock);

    let batch = engine.handle(Event::Command(Command::SetGpsSky(true)), clock.at(2));
    assert_eq!(batch.bulk.len(), 1, "one write and no status poll: {:?}", batch.bulk);
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, true)]);
    // The poll repeats the setting in force.
    let poll = engine.handle(Event::Tick, clock.at(7));
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, true)]);

    let batch = engine.handle(Event::Command(Command::SetGpsSky(false)), clock.at(8));
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);
    let poll = engine.handle(Event::Tick, clock.at(13));
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, false)]);
}

#[test]
fn engine_writes_gps_rate_at_once_when_command_sets_it() {
    let clock = Clock::new();
    let mut engine = engine_with_bridge_gps(&clock);

    let batch = engine.handle(Event::Command(Command::SetGpsRate(2)), clock.at(2));
    assert_eq!(batch.bulk.len(), 1, "one write and no status poll: {:?}", batch.bulk);
    assert_eq!(gps_writes(&batch), [valset_rate(2, false)]);
    assert_eq!(gps_writes(&engine.handle(Event::Tick, clock.at(7))), [valset_rate(2, false)]);
    assert_eq!(engine.snapshot(clock.at(7), StoreStats::default()).gps_rate_hz, 2);
}

#[test]
fn engine_clamps_gps_rate_when_command_is_out_of_range() {
    let clock = Clock::new();
    let mut engine = engine_with_bridge_gps(&clock);
    engine.handle(Event::Command(Command::SetGpsRate(1)), clock.at(2));

    let batch = engine.handle(Event::Command(Command::SetGpsRate(9)), clock.at(3));
    assert_eq!(gps_writes(&batch), [valset_rate(5, false)]);
    assert_eq!(engine.snapshot(clock.at(3), StoreStats::default()).gps_rate_hz, 5);
}

#[test]
fn engine_keeps_gps_settings_for_next_poll_when_bridge_is_not_connected() {
    let clock = Clock::new();
    let config = config_with_receivers(&Gps::bridged(DEFAULT_MAX_AGE), &Gps::detached());
    let mut engine = engine(config, &clock);

    assert!(
        gps_writes(&engine.handle(Event::Command(Command::SetGpsRate(3)), clock.at(1))).is_empty()
    );
    assert!(
        gps_writes(&engine.handle(Event::Command(Command::SetGpsSky(true)), clock.at(1)))
            .is_empty()
    );
    assert_eq!(gps_writes(&engine.handle(connected(), clock.at(2))), [valset_rate(3, true)]);
}

#[test]
fn engine_writes_no_gps_settings_when_chain_has_no_bridge_receiver() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(1));

    assert!(
        gps_writes(&engine.handle(Event::Command(Command::SetGpsRate(3)), clock.at(2))).is_empty()
    );
    assert!(
        gps_writes(&engine.handle(Event::Command(Command::SetGpsSky(true)), clock.at(2)))
            .is_empty()
    );
    // Still the rate in force, for the settings modal.
    assert_eq!(engine.snapshot(clock.at(2), StoreStats::default()).gps_rate_hz, 3);
}

#[test]
fn engine_writes_no_gps_rate_when_chain_has_no_bridge_receiver() {
    // `--no-gps`: the bridge's receiver is left as it booted.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    assert!(gps_writes(&engine.handle(connected(), clock.at(1))).is_empty());
}

/// The bridge [`connected`] announces.
const BRIDGE_MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24];

/// A database frame of `len` payload bytes, each `seed`.
fn dbd(seed: u8, len: usize) -> Vec<u8> {
    Packet { class: 0x13, id: 0x80, payload: &vec![seed; len] }.frame()
}

/// The database a bridge's file holds, dumped at `dumped_ms`: a position, and three 68-byte frames,
/// of which two fit one write.
fn saved_at(dumped_ms: i64) -> SavedAid {
    SavedAid {
        dumped_ms,
        position: Some(SavedPosition {
            frame: mga_ini_pos_llh(48.1173, 11.5167, 545.4, POSITION_ACC_M),
            fix_ms: dumped_ms,
        }),
        database: vec![dbd(1, 60), dbd(2, 60), dbd(3, 60)],
    }
}

/// [`saved_at`] an hour before the test clock starts.
fn saved() -> SavedAid {
    saved_at(EPOCH_MS - 3_600_000)
}

/// A capture reading `gps` as the bridge's receiver, with aiding on and the host's clock trusted
/// when `trusted`, connected at second 0 and given `file` as the bridge's saved database.
fn aided(gps: &Gps, clock: &Clock, trusted: bool, file: Option<SavedAid>) -> FleetEngine {
    let config = EngineConfig {
        position: chain(vec![Tier::receiver(gps.clone())]),
        gps_aid: Some(AidFiles::new("/never/opened")),
        clock_trusted: trusted,
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine.handle(Event::GpsAid(AidEvent::Loaded(file)), clock.at(0));
    engine
}

/// `gps` sending a sentence with no fix at `ms`: talking, and searching.
fn talks(gps: &Gps, clock: &Clock, ms: u64) {
    let _ = gps.feed_bytes(GSV, clock.at_ms(ms).unix_ms);
}

/// The receiver's answers to `n` aiding messages, used when `accepted`.
fn acks(n: usize, accepted: bool) -> Event {
    Event::GpsAid(AidEvent::Heard(vec![AidReply::Ack { accepted }; n]))
}

/// The time a replay at `ms` sends.
fn time_at(clock: &Clock, ms: u64) -> Vec<u8> {
    mga_ini_time_utc(clock.at_ms(ms).unix_ms, TIME_ACC)
}

/// The bridge receiver's report that it answers again.
fn receiver_answered() -> Event {
    let message = LogStr::try_from(GPS_RECEIVER_ANSWERED).expect("the text fits a LogStr");
    Event::Link(LinkEvent::Message(BridgeToHost::Log { message }))
}

#[test]
fn engine_sends_no_aiding_when_nothing_is_saved() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, None);
    talks(&gps, &clock, 100);
    for ms in (250..=3_000).step_by(250) {
        assert!(gps_writes(&tick_at(&mut engine, &clock, ms)).is_empty(), "at {ms}");
    }
}

#[test]
fn engine_sends_no_aiding_when_aiding_is_off() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let config = EngineConfig {
        position: chain(vec![Tier::receiver(gps.clone())]),
        clock_trusted: true,
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine.handle(Event::GpsAid(AidEvent::Loaded(Some(saved()))), clock.at(0));
    talks(&gps, &clock, 100);
    assert!(gps_writes(&tick_at(&mut engine, &clock, 250)).is_empty());
}

#[test]
fn engine_replays_time_then_position_then_database_when_receiver_talks() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    // Not before the receiver says anything.
    assert!(gps_writes(&tick_at(&mut engine, &clock, 100)).is_empty());
    talks(&gps, &clock, 200);

    let first = gps_writes(&tick_at(&mut engine, &clock, 250));
    let position = saved().position.expect("a position").frame;
    assert_eq!(first, [[time_at(&clock, 250), position].concat()]);
    let second = gps_writes(&engine.handle(acks(2, true), clock.at_ms(300)));
    assert_eq!(second, [[dbd(1, 60), dbd(2, 60)].concat()]);
    let third = gps_writes(&engine.handle(acks(2, true), clock.at_ms(350)));
    assert_eq!(third, [dbd(3, 60)]);
    // Once: the last write answered, nothing follows.
    assert!(gps_writes(&engine.handle(acks(1, true), clock.at_ms(400))).is_empty());
    for ms in (500..=4_000).step_by(250) {
        assert!(gps_writes(&tick_at(&mut engine, &clock, ms)).is_empty(), "at {ms}");
    }
}

#[test]
fn engine_waits_for_every_answer_when_pacing_replay_by_acks() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);

    // One of the two answers is in: the write in flight still holds the slot.
    assert!(gps_writes(&engine.handle(acks(1, true), clock.at_ms(300))).is_empty());
    assert!(gps_writes(&tick_at(&mut engine, &clock, 500)).is_empty());
    // A refusal is an answer too.
    assert_eq!(gps_writes(&engine.handle(acks(1, false), clock.at_ms(600))).len(), 1);
}

#[test]
fn engine_sends_next_write_when_ack_wait_passes_unanswered() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);

    for ms in [500, 750, 1_000] {
        assert!(gps_writes(&tick_at(&mut engine, &clock, ms)).is_empty(), "at {ms}");
    }
    let next = gps_writes(&tick_at(&mut engine, &clock, 1_250));
    assert_eq!(next, [[dbd(1, 60), dbd(2, 60)].concat()]);
    // None is sent twice.
    let last = gps_writes(&tick_at(&mut engine, &clock, 2_250));
    assert_eq!(last, [dbd(3, 60)]);
    assert!(gps_writes(&tick_at(&mut engine, &clock, 3_250)).is_empty());
}

#[test]
fn engine_sends_one_gps_write_per_batch_when_replay_meets_rate_poll() {
    // The bridge holds one write for its receiver and drops a second.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 4_900);

    // The poll's rate goes first; the replay waits a tick.
    let poll = tick_at(&mut engine, &clock, 5_000);
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, false)]);
    let first = gps_writes(&tick_at(&mut engine, &clock, 5_250));
    assert_eq!(first.len(), 1);
    assert!(first[0].starts_with(&time_at(&clock, 5_250)));

    // A write overdue at the next poll waits for the tick after it.
    let poll = tick_at(&mut engine, &clock, 10_000);
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, false)]);
    let next = gps_writes(&tick_at(&mut engine, &clock, 10_250));
    assert_eq!(next, [[dbd(1, 60), dbd(2, 60)].concat()]);
}

#[test]
fn engine_sends_one_rate_write_when_fix_gate_opens_on_poll_tick() {
    // The gate writes the sky off, and the poll writes the rate: one write carries both.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, _) = bridge_fix_capture(&gps, &clock, true);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(0));
    fixes_ticked(&mut engine, &gps, &clock, [3_000, 4_000]);
    fixes(&gps, &clock, [5_000]);
    let batch = tick_at(&mut engine, &clock, 5_000);
    assert!(!awaiting_fix(&engine, &clock), "the gate opened");
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);
}

#[test]
fn engine_holds_replay_write_when_acks_arrive_within_write_gap_of_rate() {
    // The rate may still sit in the bridge's one write slot.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);
    let poll = tick_at(&mut engine, &clock, 5_000);
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, false)]);

    // 20 ms after the rate, inside the 50 ms gap.
    assert!(gps_writes(&engine.handle(acks(2, true), clock.at_ms(5_020))).is_empty());
    let next = gps_writes(&tick_at(&mut engine, &clock, 5_250));
    assert_eq!(next, [[dbd(1, 60), dbd(2, 60)].concat()]);
}

#[test]
fn engine_sends_rate_write_at_next_tick_when_poll_lands_within_write_gap_of_replay() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);
    assert_eq!(gps_writes(&engine.handle(acks(2, true), clock.at_ms(4_980))).len(), 1);

    // 20 ms after the replayed write, inside the 50 ms gap.
    let poll = tick_at(&mut engine, &clock, 5_000);
    assert!(gps_writes(&poll).is_empty(), "{:?}", poll.bulk);
    assert!(poll.bulk.contains(&HostToBridge::GetStatus), "the poll itself goes");
    let next = tick_at(&mut engine, &clock, 5_250);
    assert_eq!(gps_writes(&next), [valset_rate(DEFAULT_RATE_HZ, false)]);
    assert!(!next.bulk.contains(&HostToBridge::GetStatus), "not a poll");
}

#[test]
fn engine_sends_sky_write_at_next_tick_when_command_lands_within_write_gap_of_rate() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, None);
    let poll = tick_at(&mut engine, &clock, 5_000);
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, false)]);

    // 20 ms after the poll's rate, inside the 50 ms gap.
    let batch = engine.handle(Event::Command(Command::SetGpsSky(true)), clock.at_ms(5_020));
    assert!(gps_writes(&batch).is_empty(), "{:?}", batch.bulk);
    let next = tick_at(&mut engine, &clock, 5_250);
    assert_eq!(gps_writes(&next), [valset_rate(DEFAULT_RATE_HZ, true)]);
    // Once: the tick after has nothing pending.
    assert!(gps_writes(&tick_at(&mut engine, &clock, 5_500)).is_empty());
}

#[test]
fn engine_sends_pending_rate_ahead_of_replay_when_both_wait_on_one_tick() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);
    assert_eq!(gps_writes(&engine.handle(acks(2, true), clock.at_ms(4_980))).len(), 1);
    // Inside the gap: the poll's rate waits.
    tick_at(&mut engine, &clock, 5_000);

    // The replayed write is answered, so both are due on the next tick: the rate goes first.
    assert!(gps_writes(&engine.handle(acks(2, true), clock.at_ms(5_010))).is_empty());
    let next = tick_at(&mut engine, &clock, 5_250);
    assert_eq!(gps_writes(&next), [valset_rate(DEFAULT_RATE_HZ, false)]);
    assert_eq!(gps_writes(&tick_at(&mut engine, &clock, 5_500)), [dbd(3, 60)]);
}

#[test]
fn engine_holds_replay_write_when_acks_arrive_while_rate_is_pending() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);
    assert_eq!(gps_writes(&engine.handle(acks(2, true), clock.at_ms(4_980))).len(), 1);
    // Inside the gap: the poll's rate waits.
    tick_at(&mut engine, &clock, 5_000);

    // Past the gap, but the rate is still owed: the answer releases no replay write.
    assert!(gps_writes(&engine.handle(acks(2, true), clock.at_ms(5_100))).is_empty());
    assert_eq!(
        gps_writes(&tick_at(&mut engine, &clock, 5_250)),
        [valset_rate(DEFAULT_RATE_HZ, false)]
    );
}

#[test]
fn engine_replays_database_when_first_write_is_longer_than_gps_write() {
    // A file's position is checked when it is read; a `SavedAid` built in code is not.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut file = saved();
    file.position.as_mut().expect("a position").frame = vec![0xAA; GPS_WRITE_MAX + 1];
    let mut engine = aided(&gps, &clock, true, Some(file));
    talks(&gps, &clock, 200);

    let lines = Logs::during(|| {
        let first = gps_writes(&tick_at(&mut engine, &clock, 250));
        assert_eq!(first, [[dbd(1, 60), dbd(2, 60)].concat()]);
        assert_eq!(gps_writes(&engine.handle(acks(2, true), clock.at_ms(300))), [dbd(3, 60)]);
        engine.handle(acks(1, true), clock.at_ms(350));
    });

    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("sent=3 acked=3 refused=0"), "{lines:?}");
    assert!(lines[0].contains("position=false time=false"), "{lines:?}");
}

#[test]
fn engine_starts_replay_when_bridge_reconnects_within_write_gap() {
    // The connect's rate goes whatever was written just before: the replay waits for it.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    assert_eq!(gps_writes(&tick_at(&mut engine, &clock, 250)).len(), 1, "replayed");

    engine.handle(disconnected("reset"), clock.at_ms(260));
    let batch = engine.handle(connected(), clock.at_ms(270));
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);
    engine.handle(Event::GpsAid(AidEvent::Loaded(Some(saved()))), clock.at_ms(270));
    talks(&gps, &clock, 400);
    let again = gps_writes(&tick_at(&mut engine, &clock, 500));
    assert_eq!(again.len(), 1);
    assert!(again[0].starts_with(&time_at(&clock, 500)));
}

#[test]
fn engine_skips_replay_when_receiver_holds_a_fix() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    gps.feed(GGA, clock.at_ms(200).unix_ms);
    assert!(gps_writes(&tick_at(&mut engine, &clock, 250)).is_empty());
    // Skipped for the connection, not postponed: losing the fix later sends nothing.
    gps.feed(GGA_NO_FIX, clock.at_ms(3_000).unix_ms);
    assert!(gps_writes(&tick_at(&mut engine, &clock, 3_250)).is_empty());
}

#[test]
fn engine_replays_again_when_receiver_is_plugged_back_in() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);
    engine.handle(acks(2, true), clock.at_ms(300));
    engine.handle(acks(2, true), clock.at_ms(350));
    engine.handle(acks(1, true), clock.at_ms(400));

    engine.handle(no_gps_receiver(), clock.at(2));
    engine.handle(receiver_answered(), clock.at(3));
    talks(&gps, &clock, 3_100);
    // It starts from its defaults: its aiding answers are off until the rate goes.
    assert!(gps_writes(&tick_at(&mut engine, &clock, 3_250)).is_empty());
    let poll = gps_writes(&tick_at(&mut engine, &clock, 5_000));
    assert_eq!(poll, [valset_rate(DEFAULT_RATE_HZ, false)]);
    let again = gps_writes(&tick_at(&mut engine, &clock, 5_250));
    let position = saved().position.expect("a position").frame;
    assert_eq!(again, [[time_at(&clock, 5_250), position].concat()]);
}

#[test]
fn engine_replays_again_when_bridge_reconnects() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);
    tick_at(&mut engine, &clock, 250);

    engine.handle(disconnected("reset"), clock.at(1));
    engine.handle(connected(), clock.at(2));
    // The runtime loads the file on each connect.
    assert!(gps_writes(&tick_at(&mut engine, &clock, 2_250)).is_empty(), "nothing loaded yet");
    engine.handle(Event::GpsAid(AidEvent::Loaded(Some(saved()))), clock.at(2));
    talks(&gps, &clock, 2_300);
    let again = gps_writes(&tick_at(&mut engine, &clock, 2_500));
    assert_eq!(again.len(), 1);
    assert!(again[0].starts_with(&time_at(&clock, 2_500)));
}

#[test]
fn engine_replays_no_time_when_clock_is_untrusted() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, false, Some(saved()));
    talks(&gps, &clock, 200);
    let first = gps_writes(&tick_at(&mut engine, &clock, 250));
    assert_eq!(first, [saved().position.expect("a position").frame]);
    // One message to answer, not two.
    assert_eq!(gps_writes(&engine.handle(acks(1, true), clock.at_ms(300))).len(), 1);
}

#[test]
fn engine_replays_time_when_trusted_clock_is_behind_the_dump() {
    // A save stamped by a fast clock in an untrusted run: the trusted clock decides alone.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let ahead = saved_at(EPOCH_MS + 3_600_000);
    let mut engine = aided(&gps, &clock, true, Some(ahead.clone()));
    talks(&gps, &clock, 200);
    let first = gps_writes(&tick_at(&mut engine, &clock, 250));
    assert_eq!(first, [[time_at(&clock, 250), ahead.position.expect("a position").frame].concat()]);
}

#[test]
fn engine_logs_aiding_sent_when_replay_ends() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    talks(&gps, &clock, 200);

    let lines = Logs::during(|| {
        tick_at(&mut engine, &clock, 250);
        engine.handle(acks(2, true), clock.at_ms(300));
        engine.handle(acks(1, true), clock.at_ms(350));
        engine.handle(acks(1, false), clock.at_ms(400));
        // The last write's answer never comes.
        tick_at(&mut engine, &clock, 1_500);
    });

    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("message=gps aiding sent"), "{lines:?}");
    assert!(
        lines[0].contains("sent=5 acked=3 refused=1 saved_age_s=3600 position=true time=true"),
        "{lines:?}"
    );
}

#[test]
fn engine_logs_aided_when_fix_held_after_replay() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let config = EngineConfig {
        auto_start: true,
        wait_for_fix: true,
        position: chain(vec![Tier::receiver(gps.clone())]),
        gps_aid: Some(AidFiles::new("/never/opened")),
        clock_trusted: true,
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine.handle(Event::GpsAid(AidEvent::Loaded(Some(saved()))), clock.at(0));
    engine.handle(stopped_up(90_000), clock.at(0));
    talks(&gps, &clock, 200);
    assert_eq!(gps_writes(&tick_at(&mut engine, &clock, 250)).len(), 1, "replayed");

    let lines = Logs::during(|| {
        fixes_ticked(&mut engine, &gps, &clock, [10_250, 11_250, 12_250]);
    });
    let held: Vec<_> = lines.iter().filter(|line| line.contains("gps fix held")).collect();
    assert_eq!(held.len(), 1, "{lines:?}");
    assert!(held[0].contains("aided=true"), "{lines:?}");
}

/// Fixes every second and ticks every 250 ms from `from_ms` until a tick polls for the database,
/// returning when it did. `None` when none did by `until_ms`.
fn ticks_until_dump_poll(
    engine: &mut FleetEngine,
    gps: &Gps,
    clock: &Clock,
    from_ms: u64,
    until_ms: u64,
) -> Option<u64> {
    (from_ms..=until_ms).step_by(250).find(|&ms| {
        if ms % 1_000 == 0 {
            gps.feed(GGA, clock.at_ms(ms).unix_ms);
        }
        gps_writes(&tick_at(engine, clock, ms)).contains(&mga_dbd_poll())
    })
}

/// A capture with nothing saved whose receiver has fixed every second since second 1 and has just
/// been polled for its database, and when it was.
fn dumping(gps: &Gps, clock: &Clock) -> (FleetEngine, u64) {
    let mut engine = aided(gps, clock, true, None);
    let polled = ticks_until_dump_poll(&mut engine, gps, clock, 1_000, 100_000);
    (engine, polled.expect("a dump poll"))
}

/// The database frames the receiver sends, as the runtime hands them over.
fn dbd_heard(frames: &[Vec<u8>]) -> Event {
    Event::GpsAid(AidEvent::Heard(frames.iter().cloned().map(AidReply::Dbd).collect()))
}

#[test]
fn engine_polls_database_when_fix_held_90_s_and_every_10_min_after() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, polled) = dumping(&gps, &clock);
    // The fix's first tick was at 1 s.
    assert_eq!(polled, 1_000 + DUMP_AFTER_FIX.as_millis() as u64);

    let next = ticks_until_dump_poll(&mut engine, &gps, &clock, polled + 250, polled + 700_000);
    assert_eq!(next, Some(polled + DUMP_EVERY.as_millis() as u64));
}

#[test]
fn engine_polls_no_database_when_fix_has_not_held_long_enough() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, None);
    // A fix lost at 60 s starts the count again.
    assert_eq!(ticks_until_dump_poll(&mut engine, &gps, &clock, 1_000, 60_000), None);
    gps.feed(GGA_NO_FIX, clock.at_ms(60_500).unix_ms);
    tick_at(&mut engine, &clock, 60_750);
    let polled = ticks_until_dump_poll(&mut engine, &gps, &clock, 61_000, 200_000);
    assert_eq!(polled, Some(61_000 + DUMP_AFTER_FIX.as_millis() as u64));
}

#[test]
fn engine_polls_no_database_when_sky_sentences_are_on() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, None);
    engine.handle(Event::Command(Command::SetGpsSky(true)), clock.at(1));
    assert_eq!(ticks_until_dump_poll(&mut engine, &gps, &clock, 1_000, 120_000), None);
    engine.handle(Event::Command(Command::SetGpsSky(false)), clock.at_ms(120_100));
    let polled = ticks_until_dump_poll(&mut engine, &gps, &clock, 120_250, 121_000);
    assert_eq!(polled, Some(120_250));
}

#[test]
fn engine_saves_database_with_position_when_dump_goes_quiet() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, polled) = dumping(&gps, &clock);
    let frames = [dbd(1, 40), dbd(2, 120), dbd(3, 8)];
    engine.handle(dbd_heard(&frames[..2]), clock.at_ms(polled + 50));
    engine.handle(dbd_heard(&frames[2..]), clock.at_ms(polled + 100));

    assert_eq!(tick_at(&mut engine, &clock, polled + 2_000).gps_aid, None, "not yet quiet");
    let batch = tick_at(&mut engine, &clock, polled + 2_250);
    let (fix, fix_ms) = gps.latest().expect("a fix");
    let position = mga_ini_pos_llh(
        fix.lat.expect("a latitude"),
        fix.lon.expect("a longitude"),
        fix.alt.expect("an altitude"),
        POSITION_ACC_M,
    );
    let expected = SavedAid {
        dumped_ms: clock.at_ms(polled + 2_250).unix_ms,
        position: Some(SavedPosition { frame: position, fix_ms }),
        database: frames.to_vec(),
    };
    assert_eq!(batch.gps_aid, Some(AidAction::Save { mac: BRIDGE_MAC, file: expected }));
    // Saved once.
    assert_eq!(tick_at(&mut engine, &clock, polled + 2_500).gps_aid, None);
}

#[test]
fn engine_discards_dump_when_link_drops() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, polled) = dumping(&gps, &clock);
    engine.handle(dbd_heard(&[dbd(1, 40)]), clock.at_ms(polled + 50));
    engine.handle(disconnected("unplugged"), clock.at_ms(polled + 100));
    engine.handle(connected(), clock.at_ms(polled + 200));
    for ms in (polled + 250..=polled + 4_000).step_by(250) {
        assert_eq!(tick_at(&mut engine, &clock, ms).gps_aid, None, "at {ms}");
    }
}

#[test]
fn engine_discards_dump_when_receiver_is_lost() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, polled) = dumping(&gps, &clock);
    engine.handle(dbd_heard(&[dbd(1, 40)]), clock.at_ms(polled + 50));
    engine.handle(no_gps_receiver(), clock.at_ms(polled + 100));
    for ms in (polled + 250..=polled + 4_000).step_by(250) {
        assert_eq!(tick_at(&mut engine, &clock, ms).gps_aid, None, "at {ms}");
    }
}

#[test]
fn engine_saves_nothing_when_no_database_frame_arrives() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, polled) = dumping(&gps, &clock);
    let give_up = polled + DUMP_GIVE_UP.as_millis() as u64;
    for ms in (polled + 250..=give_up).step_by(250) {
        assert_eq!(tick_at(&mut engine, &clock, ms).gps_aid, None, "at {ms}");
    }
    // A frame after the dump was given up belongs to none.
    engine.handle(dbd_heard(&[dbd(1, 40)]), clock.at_ms(give_up + 100));
    for ms in (give_up + 250..=give_up + 4_000).step_by(250) {
        assert_eq!(tick_at(&mut engine, &clock, ms).gps_aid, None, "at {ms}");
    }
}

#[test]
fn engine_saves_fresh_position_with_held_database_when_scan_stops() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    gps.feed(GGA, clock.at(30).unix_ms);

    let batch = engine.handle(Event::Command(Command::StopScan), clock.at(31));
    let (fix, fix_ms) = gps.latest().expect("a fix");
    let frame = mga_ini_pos_llh(
        fix.lat.expect("a latitude"),
        fix.lon.expect("a longitude"),
        fix.alt.expect("an altitude"),
        POSITION_ACC_M,
    );
    let expected = SavedAid { position: Some(SavedPosition { frame, fix_ms }), ..saved() };
    assert_eq!(batch.gps_aid, Some(AidAction::Save { mac: BRIDGE_MAC, file: expected }));
}

#[test]
fn engine_saves_nothing_when_scan_stops_without_fresh_fix() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = aided(&gps, &clock, true, Some(saved()));
    gps.feed(GGA, clock.at(30).unix_ms);
    let batch = engine.handle(Event::Command(Command::StopScan), clock.at(40));
    assert_eq!(batch.gps_aid, None);
}

#[test]
fn engine_replays_newest_database_when_loaded_file_is_older() {
    // A receiver plugged back in mid-run gets the dump this run took, whether or not it was saved.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, polled) = dumping(&gps, &clock);
    let fresh = dbd(9, 40);
    engine.handle(dbd_heard(std::slice::from_ref(&fresh)), clock.at_ms(polled + 50));
    let at = polled + 2_250;
    assert!(tick_at(&mut engine, &clock, at).gps_aid.is_some(), "dumped");

    engine.handle(disconnected("reset"), clock.at_ms(at + 100));
    engine.handle(connected(), clock.at_ms(at + 200));
    engine.handle(Event::GpsAid(AidEvent::Loaded(Some(saved()))), clock.at_ms(at + 200));
    gps.feed(GGA_NO_FIX, clock.at_ms(at + 300).unix_ms);
    let first = gps_writes(&tick_at(&mut engine, &clock, at + 500));
    assert_eq!(first.len(), 1, "time and position");
    let database = gps_writes(&engine.handle(acks(2, true), clock.at_ms(at + 600)));
    assert_eq!(database, [fresh]);
}

/// Whether the snapshot at `now` reports on the bridge's receiver.
fn shows_bridge_gps(engine: &FleetEngine, now: Now) -> bool {
    engine.snapshot(now, StoreStats::default()).gps.expect("a receiver").via_bridge
}

/// A GSV with no satellites: a sentence that parses, so the receiver is talking without a fix.
const GSV: &[u8] = b"$GPGSV,1,1,00*79\r\n";

/// `GGA` as the bridge forwards it, terminated.
fn streamed_gga() -> Vec<u8> {
    let mut bytes = GGA.to_vec();
    bytes.extend_from_slice(b"\r\n");
    bytes
}

#[test]
fn engine_snapshot_shows_host_receiver_when_bridge_receiver_is_silent() {
    let clock = Clock::new();
    let (bridge, host) = (Gps::bridged(DEFAULT_MAX_AGE), Gps::detached());
    let mut engine = engine(config_with_receivers(&bridge, &host), &clock);
    assert!(!shows_bridge_gps(&engine, clock.at(1)), "no wartui device yet");
    engine.handle(connected(), clock.at(1));
    // The host's search carries on while the bridge's receiver says nothing.
    assert!(!shows_bridge_gps(&engine, clock.at(2)));
}

#[test]
fn engine_snapshot_shows_bridge_receiver_when_it_sends_no_fix_sentences() {
    // A receiver with no sky still talks every epoch, and the view follows it finding satellites.
    let clock = Clock::new();
    let (bridge, host) = (Gps::bridged(DEFAULT_MAX_AGE), Gps::detached());
    let mut engine = engine(config_with_receivers(&bridge, &host), &clock);
    engine.handle(connected(), clock.at(1));
    let _ = bridge.feed_bytes(GSV, clock.at(2).unix_ms);
    assert!(shows_bridge_gps(&engine, clock.at(2)));
    assert!(!shows_bridge_gps(&engine, clock.at(8)), "the last sentence is past the age limit");
    engine.handle(disconnected("unplugged"), clock.at(3));
    assert!(!shows_bridge_gps(&engine, clock.at(3)), "the host's search resumes");
}

#[test]
fn engine_snapshot_shows_pinned_host_receiver_when_bridge_receiver_is_talking() {
    // `--gps PATH` positions the rows ahead of the bridge, so the view reports on it.
    let clock = Clock::new();
    let bridge = Gps::bridged(DEFAULT_MAX_AGE);
    let host = Gps::for_reader(true, true, DEFAULT_MAX_AGE);
    let mut engine = engine(config_with_receivers(&bridge, &host), &clock);
    engine.handle(connected(), clock.at(1));
    let _ = bridge.feed_bytes(&streamed_gga(), clock.at(2).unix_ms);
    assert!(!shows_bridge_gps(&engine, clock.at(2)));
}

#[test]
fn engine_snapshot_shows_bridge_receiver_when_chain_has_no_host_receiver_and_bridge_connects() {
    // `--gps bridge`: the bridge's receiver is the only one, so it is shown connecting before its
    // first fix.
    let clock = Clock::new();
    let position = chain(vec![Tier::receiver(Gps::bridged(DEFAULT_MAX_AGE))]);
    let mut engine = engine(EngineConfig { position, ..Default::default() }, &clock);
    engine.handle(connected(), clock.at(1));
    assert!(shows_bridge_gps(&engine, clock.at(2)));
}

#[test]
fn engine_snapshot_shows_no_receiver_when_chain_has_no_host_receiver_and_no_bridge_is_connected() {
    // Nothing is being read, so nothing is shown rather than a receiver that never connects.
    let clock = Clock::new();
    let position = chain(vec![Tier::receiver(Gps::bridged(DEFAULT_MAX_AGE))]);
    let mut engine = engine(EngineConfig { position, ..Default::default() }, &clock);
    let gps = |engine: &FleetEngine| engine.snapshot(clock.at(2), StoreStats::default()).gps;
    assert_eq!(gps(&engine), None, "no wartui device yet");
    engine.handle(connected(), clock.at(1));
    engine.handle(disconnected("unplugged"), clock.at(1));
    assert_eq!(gps(&engine), None, "the device has gone");
}

/// An engine whose chain holds the bridge's receiver only, as under `--sim`, connected.
fn bridge_only_engine(clock: &Clock) -> FleetEngine {
    let position = chain(vec![Tier::receiver(Gps::bridged(DEFAULT_MAX_AGE))]);
    let mut engine = engine(EngineConfig { position, ..Default::default() }, clock);
    engine.handle(connected(), clock.at(1));
    engine
}

/// The P4's report that no receiver answers on its GPS port.
fn no_gps_receiver() -> Event {
    let message = LogStr::try_from(NO_GPS_RECEIVER).expect("the text fits a LogStr");
    Event::Link(LinkEvent::Message(BridgeToHost::Error { message }))
}

/// The GPS status the snapshot at `now` reports.
fn shown_gps_status(engine: &FleetEngine, now: Now) -> GpsStatus {
    engine.snapshot(now, StoreStats::default()).gps.expect("a receiver").status
}

#[test]
fn engine_snapshot_shows_connecting_when_bridge_has_not_reported_its_receiver() {
    let clock = Clock::new();
    let engine = bridge_only_engine(&clock);
    assert_eq!(shown_gps_status(&engine, clock.at(2)), GpsStatus::Connecting);
}

#[test]
fn engine_snapshot_shows_no_receiver_when_bridge_reports_none_and_chain_has_no_host_receiver() {
    let clock = Clock::new();
    let mut engine = bridge_only_engine(&clock);
    engine.handle(no_gps_receiver(), clock.at(1));
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    let gps = snapshot.gps.expect("a receiver");
    assert_eq!(gps.status, GpsStatus::NoReceiver);
    assert!(gps.via_bridge, "the device's receiver, as `g` names it");
}

/// A chain as `wartui_app::position::Sources::chain` builds a phone's: the bridge's receiver,
/// then the phone's location feed, standing down while the receiver holds a fix run.
fn phone_chain(bridge: &Gps, feed: &FixFeed) -> PositionChain {
    chain(vec![
        Tier::receiver(bridge.clone()),
        Tier::fixes(feed.clone()).standing_down(StandDown::WhileAboveFixed),
    ])
}

/// An engine on a phone's chain, connected.
fn phone_engine(bridge: &Gps, feed: &FixFeed, clock: &Clock) -> FleetEngine {
    let position = phone_chain(bridge, feed);
    let mut engine = engine(EngineConfig { position, ..Default::default() }, clock);
    engine.handle(connected(), clock.at(1));
    engine
}

/// A phone's fix taken at `at_ms`, 8 m accurate.
fn phone_fix(at_ms: i64) -> LocationFix {
    LocationFix {
        lat: 37.7749,
        lon: -122.4194,
        alt_msl: None,
        accuracy_m: Some(8.0),
        at_ms,
        mock: false,
    }
}

#[test]
fn engine_snapshot_shows_no_receiver_when_bridge_lacks_gps_and_a_feed_is_in_the_chain() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let mut engine = phone_engine(&Gps::bridged(DEFAULT_MAX_AGE), &feed, &clock);
    let gps = |engine: &FleetEngine| engine.snapshot(clock.at(2), StoreStats::default()).gps;
    assert_eq!(gps(&engine), None, "not connecting while the device has yet to say");
    engine.handle(no_gps_receiver(), clock.at(1));
    assert_eq!(gps(&engine), None, "the phone places the rows, so no receiver is no line");
}

#[test]
fn engine_snapshot_shows_bridge_receiver_when_it_talks_and_a_feed_is_in_the_chain() {
    let clock = Clock::new();
    let bridge = Gps::bridged(DEFAULT_MAX_AGE);
    let engine = phone_engine(&bridge, &FixFeed::new(DEFAULT_MAX_AGE), &clock);
    bridge.feed(GGA, clock.at(1).unix_ms);
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert!(snapshot.gps.expect("the device's receiver").via_bridge);
}

#[test]
fn engine_snapshot_drops_bridge_receiver_when_it_goes_quiet_and_a_feed_is_in_the_chain() {
    let clock = Clock::new();
    let bridge = Gps::bridged(DEFAULT_MAX_AGE);
    let engine = phone_engine(&bridge, &FixFeed::new(DEFAULT_MAX_AGE), &clock);
    let shown = |s| engine.snapshot(clock.at(s), StoreStats::default()).gps.is_some();
    bridge.feed(GGA, clock.at(1).unix_ms);
    assert!(shown(2), "talking");
    assert!(!shown(10), "quiet past the staleness limit");
    bridge.feed(GGA, clock.at(11).unix_ms);
    assert!(shown(11), "talking again");
}

#[test]
fn engine_snapshot_shows_bridge_receiver_when_it_rejects_lines_and_a_feed_is_in_the_chain() {
    // Lines that all fail their checksum never make the receiver talk, yet name a fault.
    let clock = Clock::new();
    let bridge = Gps::bridged(DEFAULT_MAX_AGE);
    let engine = phone_engine(&bridge, &FixFeed::new(DEFAULT_MAX_AGE), &clock);
    bridge.feed(GGA_BAD_CHECKSUM, clock.at(1).unix_ms);
    assert!(!bridge.is_talking(clock.at(2).unix_ms));
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    let gps = snapshot.gps.expect("the device's receiver");
    assert!(gps.via_bridge);
    assert_eq!(gps.counters.rejected, 1);
}

#[test]
fn engine_snapshot_carries_feed_loss_when_location_is_denied() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let engine = phone_engine(&Gps::bridged(DEFAULT_MAX_AGE), &feed, &clock);
    let platform =
        || engine.snapshot(clock.at(2), StoreStats::default()).platform.expect("the phone's feed");
    let at_ms = clock.at(2).unix_ms;
    assert_eq!(feed.push(phone_fix(at_ms), at_ms), Pushed::Taken);
    let placing = platform();
    assert!(placing.fresh);
    assert_eq!(
        (placing.last_fix_ms, placing.accuracy_m, placing.loss),
        (Some(at_ms), Some(8.0), None)
    );

    feed.lost(FeedLoss::Denied);
    let denied = platform();
    assert_eq!(denied.loss, Some(FeedLoss::Denied));
    assert!(!denied.fresh, "a loss ends the fix run");

    let engine = bridge_only_engine(&clock);
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert_eq!(snapshot.platform, None, "a chain with no feed");
}

#[test]
fn engine_snapshot_shows_no_receiver_when_bridge_reports_its_gps_bus_refused() {
    let clock = Clock::new();
    let mut engine = bridge_only_engine(&clock);
    let message = LogStr::try_from(GPS_BUS_REFUSED).expect("the text fits a LogStr");
    engine.handle(Event::Link(LinkEvent::Message(BridgeToHost::Error { message })), clock.at(1));
    assert_eq!(shown_gps_status(&engine, clock.at(2)), GpsStatus::NoReceiver);
}

#[test]
fn engine_snapshot_shows_connecting_when_bridge_says_its_receiver_answered() {
    let clock = Clock::new();
    let mut engine = bridge_only_engine(&clock);
    engine.handle(no_gps_receiver(), clock.at(1));
    let message = LogStr::try_from(GPS_RECEIVER_ANSWERED).expect("the text fits a LogStr");
    engine.handle(Event::Link(LinkEvent::Message(BridgeToHost::Log { message })), clock.at(2));
    assert_eq!(shown_gps_status(&engine, clock.at(2)), GpsStatus::Connecting);
}

#[test]
fn engine_snapshot_shows_connecting_when_bridge_reconnects_after_reporting_none() {
    // A new bridge life says again whether it has a receiver, right after its `Ready`.
    let clock = Clock::new();
    let mut engine = bridge_only_engine(&clock);
    engine.handle(no_gps_receiver(), clock.at(1));
    engine.handle(disconnected("unplugged"), clock.at(2));
    engine.handle(connected(), clock.at(3));
    assert_eq!(shown_gps_status(&engine, clock.at(3)), GpsStatus::Connecting);
}

#[test]
fn engine_records_gps_setting_when_bridge_is_connected() {
    // `run` builds the bridge's receiver for every capture, so its presence in the chain alone
    // says nothing about whether a receiver is being read.
    let clock = Clock::new();
    let position = chain(vec![Tier::receiver(Gps::bridged(DEFAULT_MAX_AGE))]);
    let mut engine = engine(EngineConfig { position, ..Default::default() }, &clock);
    assert!(!engine.capture_settings().gps, "no wartui device yet");
    engine.handle(connected(), clock.at(2));
    assert!(engine.capture_settings().gps);
    engine.handle(disconnected("unplugged"), clock.at(3));
    assert!(!engine.capture_settings().gps);
}

#[test]
fn engine_records_gps_setting_when_chain_has_host_receiver() {
    let clock = Clock::new();
    let position = chain(vec![Tier::receiver(Gps::detached())]);
    let engine = engine(EngineConfig { position, ..Default::default() }, &clock);
    assert!(engine.capture_settings().gps);
}

#[test]
fn engine_records_no_gps_setting_when_chain_has_no_receiver() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(1));
    assert!(!engine.capture_settings().gps);
}

#[test]
fn engine_skips_status_poll_when_link_down() {
    // Every poll at a closed link is a command queued to be thrown away.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    engine.handle(connected(), clock.at(1));
    engine.handle(disconnected("cable"), clock.at(2));

    assert!(engine.handle(Event::Tick, clock.at(60)).bulk.is_empty());
}

#[test]
fn engine_drops_oldest_tail_entry_when_tail_full() {
    let clock = Clock::new();
    let config = EngineConfig { tail_len: 4, ..Default::default() };
    let mut engine = engine(config, &clock);
    introduce(&mut engine, &clock, NODE);

    for n in 0..10u8 {
        let bssid = format!("AA:BB:CC:DD:EE:{n:02X}");
        engine.handle(observation(NODE, &bssid, -60), clock.at(u64::from(n) + 1));
    }

    let snapshot = engine.snapshot(clock.at(11), StoreStats::default());
    assert_eq!(snapshot.tail.len(), 4);
    assert_eq!(snapshot.tail[0].bssid[5], 6, "oldest kept");
    assert_eq!(snapshot.tail[3].bssid[5], 9, "newest last");
}

#[test]
fn engine_renders_tail_ssid_as_text_when_ssid_cloaked_or_has_nul() {
    // An interior NUL is not padding: it survives the trim, and a terminal handed
    // one silently shows a shorter name than the one on the air.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig { tail_len: 4, ..Default::default() }, &clock);
    introduce(&mut engine, &clock, NODE);

    engine.handle(named_observation(NODE, "AA:BB:CC:DD:EE:01", -60, &[0u8; 8]), clock.at(1));
    engine.handle(named_observation(NODE, "AA:BB:CC:DD:EE:02", -60, b"a\0b"), clock.at(2));

    let snapshot = engine.snapshot(clock.at(3), StoreStats::default());
    assert_eq!(snapshot.tail[0].ssid, "", "nothing but padding is a hidden network");
    assert_eq!(snapshot.tail[1].ssid, "a\u{FFFD}b");
}

#[test]
fn engine_keeps_no_tail_when_tail_len_is_default() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    introduce(&mut engine, &clock, NODE);

    engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));

    assert_eq!(counters(&engine).observations, 1, "recorded all the same");
    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert!(snapshot.tail.is_empty());
}

#[test]
fn engine_attaches_position_when_sighting_arrives() {
    let clock = Clock::new();
    let config = EngineConfig {
        position: chain(vec![Tier::fixed(37.7749, -122.4194, Some(16.0))]),
        ..Default::default()
    };
    let mut engine = engine(config, &clock);
    introduce(&mut engine, &clock, NODE);

    let batch = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));
    let Record::Observation(obs) = &batch.records[0] else { panic!("expected an observation") };

    assert_eq!(obs.fix.source, PositionSource::Static);
    assert_eq!(obs.fix.lat, Some(37.7749));
}

/// A GGA fix at 48.1173N, 11.5167E — somewhere very much not San Francisco,
/// so which tier answered is visible in the coordinates alone.
const GGA: &[u8] = b"$GPGGA,123519.00,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*69";

/// [`GGA`] with its checksum wrong, as a receiver at the wrong rate or on a bad cable sends.
const GGA_BAD_CHECKSUM: &[u8] =
    b"$GPGGA,123519.00,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*00";

/// The observation in a batch, wherever the node-seen row landed relative to it.
fn observed(batch: &wartui_core::ActionBatch) -> &wartui_core::record::Observation {
    batch
        .records
        .iter()
        .find_map(|r| match r {
            Record::Observation(obs) => Some(obs),
            _ => None,
        })
        .expect("an observation")
}

#[test]
fn engine_switches_to_gps_when_fix_arrives() {
    // The reason the source is a column and not a capture-wide setting.
    let clock = Clock::new();
    let gps = Gps::detached();
    let config = EngineConfig {
        position: chain(vec![
            Tier::receiver(gps.clone()),
            Tier::fixed(37.7749, -122.4194, Some(16.0)),
        ]),
        ..Default::default()
    };
    let mut engine = engine(config, &clock);
    introduce(&mut engine, &clock, NODE);

    let indoors = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:01", -60), clock.at(1));
    let indoors = observed(&indoors);
    assert_eq!(indoors.fix.source, PositionSource::Static);

    gps.feed(GGA, clock.at(10).unix_ms);
    let outdoors = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:02", -60), clock.at(11));
    let outdoors = observed(&outdoors);
    assert_eq!(outdoors.fix.source, PositionSource::Gps);
    assert_eq!(outdoors.fix.accuracy, Some(4.5));
    assert!((outdoors.fix.lat.expect("a latitude") - 48.1173).abs() < 1e-4);
}

#[test]
fn engine_falls_back_to_static_when_gps_fix_stale() {
    // Not "keeps the last fix forever": at driving speed a minute-old position is
    // a different street.
    let clock = Clock::new();
    let gps = Gps::detached();
    let config = EngineConfig {
        position: chain(vec![
            Tier::receiver(gps.clone()),
            Tier::fixed(37.7749, -122.4194, Some(16.0)),
        ]),
        ..Default::default()
    };
    let mut engine = engine(config, &clock);
    introduce(&mut engine, &clock, NODE);
    gps.feed(GGA, clock.at(10).unix_ms);

    let fresh = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:03", -60), clock.at(12));
    let fresh = observed(&fresh);
    assert_eq!(fresh.fix.source, PositionSource::Gps);

    let stale = engine.handle(observation(NODE, "AA:BB:CC:DD:EE:04", -60), clock.at(60));
    let stale = observed(&stale);
    assert_eq!(stale.fix.source, PositionSource::Static);
    assert_eq!(stale.fix.lat, Some(37.7749));

    // And the snapshot says the same thing, so header and rows cannot disagree.
    let snapshot = engine.snapshot(clock.at(60), StoreStats::default());
    assert_eq!(snapshot.position.source, PositionSource::Static);
    assert!(snapshot.gps.is_some(), "the receiver is still configured, just not believed");
}

#[test]
fn engine_records_raw_frame_only_when_record_raw() {
    let clock = Clock::new();
    let mut off = engine(EngineConfig::default(), &clock);
    let mut on = engine(EngineConfig { record_raw: true, ..Default::default() }, &clock);

    let raw = |batch: &wartui_core::ActionBatch| -> Vec<wartui_core::record::RawFrame> {
        batch
            .records
            .iter()
            .filter_map(|r| match r {
                Record::Raw(raw) => Some(raw.clone()),
                _ => None,
            })
            .collect()
    };
    let body = beat_msg(NODE, 1).encode();
    assert!(raw(&off.handle(heartbeat(NODE, 1), clock.at(1))).is_empty());
    let kept = raw(&on.handle(heartbeat(NODE, 1), clock.at(1)));
    assert_eq!(
        kept,
        [wartui_core::record::RawFrame {
            rx_at_ms: clock.at(1).unix_ms,
            slot: slot_of(NODE),
            kind: UpType::Heartbeat.as_u8(),
            bytes: body.to_vec(),
        }],
        "the record as it arrived, with the slot and type it came under"
    );
}

#[test]
fn engine_counts_bridge_drops_since_attach_when_status_arrives() {
    // A bridge left powered with nothing attached drops everything it hears, so
    // its own counter is dominated by history. What matters is *this* capture.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let status = |dropped_tx| {
        Event::Link(LinkEvent::Message(BridgeToHost::Status {
            rx_count: 1363,
            dropped_tx,
            uptime_ms: 3_240_000,
            rx_oversize: 0,
            queues: Default::default(),
            radio_link: RadioLinkStats::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            pool: ChannelPool::All,
            planner: wartui_proto::plan::PlanSettings::DEFAULT,
            scan: ScanMode::Stopped,
            ble: None,
            present: ALL_PRESENT,
            sd: None,
            bluetooth: Default::default(),
            health: Default::default(),
        }))
    };

    engine.handle(connected(), clock.at(1));
    engine.handle(status(1300), clock.at(2));
    let seen = |engine: &FleetEngine| {
        engine.snapshot(clock.at(9), StoreStats::default()).bridge_status.expect("a status")
    };
    assert_eq!(seen(&engine).dropped_since_attach, 0, "1300 of them predate us");
    assert_eq!(seen(&engine).dropped_tx, 1300, "the absolute count is still available");

    engine.handle(status(1305), clock.at(7));
    assert_eq!(seen(&engine).dropped_since_attach, 5, "these five are ours");

    // The bridge restarted and began again from zero, so the old baseline would
    // underflow or hide real losses.
    engine.handle(status(2), clock.at(8));
    assert_eq!(seen(&engine).dropped_since_attach, 0);
    engine.handle(status(9), clock.at(9));
    assert_eq!(seen(&engine).dropped_since_attach, 7);
}

#[test]
fn engine_records_bridge_status_when_reply_arrives() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let queues: QueueStats =
        [QueueStat { queue: QueueId::HostBulk, capacity: 262_144, high_water: 1_024, dropped: 5 }]
            .into_iter()
            .collect();
    let radio_link = RadioLinkStats {
        packets: 48_210,
        crc_fail: 2,
        bad_magic: 0,
        seq_gap: 0,
        uart_errors: 1,
        radio_crc_fail: 0,
        radio_bad_magic: 0,
        radio_seq_gap: 0,
        radio_uart_errors: 0,
    };
    let fan = Some(FanStats { duty: FanDuty::new(40).expect("in range"), rpm: Some(1830) });
    let supply = Some(SupplyStats {
        lost: 2,
        lost_at_ms: Some(3_100_000),
        back_at_ms: Some(3_102_100),
        out: false,
    });
    let status = |dropped_tx, uptime_ms, queues: &QueueStats, radio_link, fan, supply| {
        Event::Link(LinkEvent::Message(BridgeToHost::Status {
            rx_count: 1363,
            dropped_tx,
            uptime_ms,
            rx_oversize: 17,
            queues: queues.clone(),
            radio_link,
            host_uart_errors: 0,
            fan,
            supply,
            pool: ChannelPool::All,
            planner: wartui_proto::plan::PlanSettings::DEFAULT,
            scan: ScanMode::Stopped,
            ble: None,
            present: ALL_PRESENT,
            sd: None,
            bluetooth: Default::default(),
            health: Default::default(),
        }))
    };
    let statuses = |batch: &ActionBatch| -> Vec<BridgeStatusSeen> {
        batch
            .records
            .iter()
            .filter_map(|r| match r {
                Record::BridgeStatus(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    };

    engine.handle(connected(), clock.at(1));
    let first =
        engine.handle(status(1300, 3_240_000, &queues, radio_link, fan, supply), clock.at(2));
    // Lower than before: the bridge rebooted, and the row keeps what it said.
    let rebooted = RadioLinkStats::default();
    let second =
        engine.handle(status(2, 4_000, &QueueStats::new(), rebooted, None, None), clock.at(7));

    assert_eq!(
        statuses(&first),
        vec![BridgeStatusSeen {
            rx_at_ms: clock.at(2).unix_ms,
            rx_count: 1363,
            dropped_tx: 1300,
            uptime_ms: 3_240_000,
            host_frames: 0,
            rx_oversize: 17,
            queues,
            radio_link,
            host_uart_errors: 0,
            fan,
            supply,
            slots_present: ALL_PRESENT,
            bluetooth: BluetoothStatus::default(),
            health: Default::default(),
        }]
    );
    assert_eq!(
        statuses(&second),
        vec![BridgeStatusSeen {
            rx_at_ms: clock.at(7).unix_ms,
            rx_count: 1363,
            dropped_tx: 2,
            uptime_ms: 4_000,
            host_frames: 0,
            rx_oversize: 17,
            queues: QueueStats::new(),
            radio_link: rebooted,
            host_uart_errors: 0,
            fan: None,
            supply: None,
            slots_present: ALL_PRESENT,
            bluetooth: BluetoothStatus::default(),
            health: Default::default(),
        }]
    );
    let shown = engine.snapshot(clock.at(7), StoreStats::default()).bridge_status;
    assert_eq!(shown.and_then(|status| status.fan), None, "the latest reply's fan");
}

#[test]
fn engine_passes_bluetooth_section_to_store_and_view_when_status_arrives() {
    // The engine reads nothing in it: the store keeps it and the view shows the host link.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let bluetooth = BluetoothStatus {
        owner: HostOwner::Bluetooth,
        bonds: 2,
        window: PairWindow::Open { secs: 87 },
        central: Some(Central {
            encrypted: true,
            bonded: true,
            mtu: 247,
            phy: 2,
            interval_us: 30_000,
        }),
        counters: BleCounters {
            pairings: 1,
            resynced_bytes: 244,
            last_disconnect: 0x13,
            ..BleCounters::default()
        },
        wardrive_esp: false,
    };
    engine.handle(connected(), clock.at(1));
    let batch = engine.handle(
        Event::Link(LinkEvent::Message(BridgeToHost::Status {
            rx_count: 0,
            dropped_tx: 0,
            uptime_ms: 9_000,
            rx_oversize: 0,
            queues: QueueStats::new(),
            radio_link: RadioLinkStats::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            pool: ChannelPool::All,
            planner: wartui_proto::plan::PlanSettings::DEFAULT,
            scan: ScanMode::Stopped,
            ble: None,
            present: ALL_PRESENT,
            sd: None,
            bluetooth,
            health: Default::default(),
        })),
        clock.at(2),
    );
    let recorded: Vec<BluetoothStatus> = batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::BridgeStatus(s) => Some(s.bluetooth),
            _ => None,
        })
        .collect();
    assert_eq!(recorded, [bluetooth]);
    let shown = engine.snapshot(clock.at(2), StoreStats::default()).bridge_status;
    assert_eq!(shown.map(|status| status.bluetooth), Some(bluetooth));
}

#[test]
fn engine_passes_health_to_store_and_view_when_status_arrives() {
    // The engine reads nothing in it: the store keeps it and the view shows it.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let health = BridgeHealth {
        p4_die_temp: DieTemp::from_c(47),
        radio: Some(RadioHealth {
            die_temp: DieTemp::from_c(41),
            vdd: Vdd::from_mv(3_300),
            heap_used: 90_000,
            heap_free: 70_000,
            heap_high_water: 101_000,
        }),
    };
    let Event::Link(LinkEvent::Message(mut status)) = slots_status(ChannelPool::All, 0) else {
        unreachable!()
    };
    if let BridgeToHost::Status { health: field, .. } = &mut status {
        *field = health;
    }
    engine.handle(connected(), clock.at(1));
    let batch = engine.handle(Event::Link(LinkEvent::Message(status)), clock.at(2));
    let recorded: Vec<BridgeHealth> = batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::BridgeStatus(s) => Some(s.health),
            _ => None,
        })
        .collect();
    assert_eq!(recorded, [health]);
    let shown = engine.snapshot(clock.at(2), StoreStats::default()).bridge_status;
    assert_eq!(shown.map(|status| status.health), Some(health));
}

#[test]
fn engine_keeps_disconnect_cause_until_link_returns_when_usb_takes_bridge() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let cause =
        |engine: &FleetEngine| engine.snapshot(clock.at(9), StoreStats::default()).link_cause;
    engine.handle(connected(), clock.at(1));
    assert_eq!(cause(&engine), None);

    engine.handle(
        Event::Link(LinkEvent::Disconnected {
            reason: USB_TOOK_DEVICE.to_owned(),
            cause: DisconnectCause::UsbTookBridge,
        }),
        clock.at(2),
    );
    assert_eq!(cause(&engine), Some(DisconnectCause::UsbTookBridge));

    // The handback's `Ready`.
    engine.handle(connected(), clock.at(3));
    assert_eq!(cause(&engine), None);
}

#[test]
fn engine_replaces_pairing_cause_when_subscription_is_through() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let down = |reason: &str, cause| {
        Event::Link(LinkEvent::Disconnected { reason: reason.to_owned(), cause })
    };
    let ready = "waiting for 44:C0 to answer";
    engine.handle(
        down(
            "pairing: click Connect if macOS shows a dialog for 44:C0",
            DisconnectCause::AwaitingPairing,
        ),
        clock.at(1),
    );
    engine.handle(down(ready, DisconnectCause::AwaitingReady), clock.at(2));
    let snapshot = engine.snapshot(clock.at(3), StoreStats::default());
    assert_eq!(snapshot.link_cause, Some(DisconnectCause::AwaitingReady));
    assert_eq!(snapshot.link_error.as_deref(), Some(ready));
    assert!(!snapshot.link_up);

    engine.handle(connected(), clock.at(4));
    let snapshot = engine.snapshot(clock.at(5), StoreStats::default());
    assert_eq!(snapshot.link_cause, None);
    assert_eq!(snapshot.link_error, None);
}

#[test]
fn engine_records_host_frames_when_status_reply_arrives() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(1));
    engine.handle(heartbeat(NODE, 1), clock.at(2));
    engine.handle(stray(0), clock.at(2));
    engine.handle(observation(NODE, "AA:BB:CC:DD:EE:FF", -60), clock.at(3));

    let batch = engine.handle(
        Event::Link(LinkEvent::Message(BridgeToHost::Status {
            rx_count: 10,
            dropped_tx: 0,
            uptime_ms: 9_000,
            rx_oversize: 0,
            queues: Default::default(),
            radio_link: RadioLinkStats::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            pool: ChannelPool::All,
            planner: wartui_proto::plan::PlanSettings::DEFAULT,
            scan: ScanMode::Stopped,
            ble: None,
            present: ALL_PRESENT,
            sd: None,
            bluetooth: Default::default(),
            health: Default::default(),
        })),
        clock.at(4),
    );
    let host_frames: Vec<u64> = batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::BridgeStatus(s) => Some(s.host_frames),
            _ => None,
        })
        .collect();
    assert_eq!(host_frames, vec![3], "every node record read off the link, the stray included");
    assert_eq!(counters(&engine).frames, 3);
}

/// The one host row in a batch.
fn host_status(batch: &ActionBatch) -> HostStatus {
    let rows: Vec<HostStatus> = batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::HostStatus(h) => Some(*h),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 1, "exactly one host row");
    rows[0]
}

#[test]
fn engine_records_host_status_when_host_sample_arrives() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    // The garbled frame below counts only on a link that is up.
    engine.handle(connected(), clock.at(0));
    introduce(&mut engine, &clock, NODE);
    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -60,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let frame = batch(1, &[msg]);
    engine.handle(sightings_at(NODE, &frame, 0), clock.at(1));
    engine.handle(sightings_at(NODE, &frame, 4_000), clock.at(1));
    engine.handle(Event::Link(LinkEvent::Garbled(LinkError::Corrupt)), clock.at(1));

    let sample = HostSample {
        store: StoreStats { written: 40, dropped: 2, failed: 3, failure: Some(WriteFailure::Full) },
        peaks: StorePeaks { queue: 17, commit_us: 5_300 },
        health: Health {
            throttled: Some(0x50005),
            soc_temp_mc: Some(61_234),
            battery_mv: Some(4_185),
            battery_ma: Some(-21),
            battery_pct: Some(76),
        },
        free_bytes: None,
    };
    let row = host_status(&engine.handle(Event::HostSample(sample), clock.at(5)));
    assert_eq!(
        row,
        HostStatus {
            at_ms: clock.at(5).unix_ms,
            frames: 3,
            duplicate_batches: 1,
            garbled: 1,
            store_written: 40,
            // Every row lost, whichever way.
            store_dropped: 5,
            store_queue_peak: 17,
            store_commit_peak_us: 5_300,
            throttled: Some(0x50005),
            soc_temp_mc: Some(61_234),
            battery_mv: Some(4_185),
            battery_ma: Some(-21),
            battery_pct: Some(76),
            ..row
        }
    );
    assert_eq!((row.undecodable, row.incompatible), (0, 0));
}

#[test]
fn engine_records_no_battery_pct_when_sample_reads_past_100() {
    // A phone app passes the charge through unchecked; past 100 it is no charge at all.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let sample = |pct| HostSample {
        store: StoreStats::default(),
        peaks: StorePeaks::default(),
        health: Health {
            battery_mv: Some(4_185),
            battery_ma: Some(-21),
            battery_pct: Some(pct),
            ..Health::default()
        },
        free_bytes: None,
    };
    let past = host_status(&engine.handle(Event::HostSample(sample(150)), clock.at(1)));
    assert_eq!(
        (past.battery_mv, past.battery_ma, past.battery_pct),
        (Some(4_185), Some(-21), None)
    );
    let full = host_status(&engine.handle(Event::HostSample(sample(100)), clock.at(2)));
    assert_eq!(full.battery_pct, Some(100), "100 is a full charge");
}

#[test]
fn engine_shows_host_health_in_snapshot_when_host_sample_arrives() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    assert_eq!(engine.snapshot(clock.at(0), StoreStats::default()).host, Health::default());
    let health = Health {
        soc_temp_mc: Some(56_600),
        battery_mv: Some(4_185),
        battery_pct: Some(56),
        ..Health::default()
    };
    let sample = HostSample { health, ..HostSample::default() };
    engine.handle(Event::HostSample(sample), clock.at(1));
    assert_eq!(engine.snapshot(clock.at(1), StoreStats::default()).host, health);
}

#[test]
fn engine_shows_no_battery_pct_in_snapshot_when_sample_reads_past_100() {
    // The snapshot and the recorded row take the charge alike.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let health = Health { soc_temp_mc: Some(56_600), battery_pct: Some(101), ..Health::default() };
    let sample = HostSample { health, ..HostSample::default() };
    let row = host_status(&engine.handle(Event::HostSample(sample), clock.at(1)));
    let host = engine.snapshot(clock.at(1), StoreStats::default()).host;
    assert_eq!((host.soc_temp_mc, host.battery_pct), (Some(56_600), None));
    assert_eq!(row.battery_pct, None);
}

/// What a capture's engine asks for on a host sample with `free_bytes` left, its writes having
/// failed as `failure` says.
fn stop_asked(
    engine: &mut FleetEngine,
    now: Now,
    free_bytes: Option<u64>,
    failure: Option<WriteFailure>,
) -> Option<StopReason> {
    let store = StoreStats { failed: u64::from(failure.is_some()), failure, ..Default::default() };
    let sample = HostSample { store, free_bytes, ..HostSample::default() };
    let batch = engine.handle(Event::HostSample(sample), now);
    assert_eq!(batch.records.len(), 1, "the host row is written either way");
    assert_eq!(engine.snapshot(now, store).free_bytes, free_bytes);
    batch.stop
}

/// An engine that drives a capture.
fn capturing(clock: &Clock) -> FleetEngine {
    engine(EngineConfig { auto_start: true, ..EngineConfig::default() }, clock)
}

#[test]
fn engine_asks_for_no_stop_when_space_is_at_or_above_the_reserve() {
    let clock = Clock::new();
    let mut engine = capturing(&clock);
    assert_eq!(stop_asked(&mut engine, clock.at(5), Some(WARN), None), None);
    assert_eq!(stop_asked(&mut engine, clock.at(10), Some(RESERVE), None), None);
    assert_eq!(engine.snapshot(clock.at(10), StoreStats::default()).stopping, None);
}

#[test]
fn engine_asks_for_one_stop_when_space_falls_below_the_reserve() {
    let clock = Clock::new();
    let mut engine = capturing(&clock);
    let reason = StopReason::LowSpace { free: RESERVE - 1 };
    assert_eq!(stop_asked(&mut engine, clock.at(5), Some(RESERVE - 1), None), Some(reason));
    // The first reason stands, whatever the samples during the stop read.
    assert_eq!(stop_asked(&mut engine, clock.at(6), Some(0), Some(WriteFailure::Full)), None);
    assert_eq!(stop_asked(&mut engine, clock.at(7), Some(WARN), None), None);
    assert_eq!(engine.snapshot(clock.at(7), StoreStats::default()).stopping, Some(reason));
}

#[test]
fn engine_asks_for_stop_when_a_write_found_the_disk_full() {
    let clock = Clock::new();
    // Unreadable, with room made since the write failed, or under the reserve after something else
    // took the space between two samples: the write already failed, so the disk is full rather than
    // nearly so.
    for free in [None, Some(WARN), Some(RESERVE - 1), Some(0)] {
        let mut engine = capturing(&clock);
        let asked = stop_asked(&mut engine, clock.at(5), free, Some(WriteFailure::Full));
        assert_eq!(asked, Some(StopReason::DiskFull), "{free:?}");
    }
}

#[test]
fn engine_asks_for_no_stop_when_space_is_unread_or_write_failed_otherwise() {
    let clock = Clock::new();
    let mut engine = capturing(&clock);
    assert_eq!(stop_asked(&mut engine, clock.at(5), None, None), None);
    assert_eq!(stop_asked(&mut engine, clock.at(10), None, Some(WriteFailure::Other)), None);
}

#[test]
fn engine_asks_for_no_stop_when_it_drives_no_capture() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    assert_eq!(stop_asked(&mut engine, clock.at(5), Some(0), Some(WriteFailure::Full)), None);
}

#[test]
fn engine_asks_for_no_stop_when_run_is_ending_already() {
    let clock = Clock::new();
    let mut engine = capturing(&clock);
    engine.end();
    assert_eq!(stop_asked(&mut engine, clock.at(5), Some(0), Some(WriteFailure::Full)), None);
    assert_eq!(engine.snapshot(clock.at(5), StoreStats::default()).stopping, None);
}

fn garbled() -> Event {
    Event::Link(LinkEvent::Garbled(LinkError::Corrupt))
}

#[test]
fn engine_ignores_garbled_frame_when_link_is_down() {
    // Ahead of the first `Ready`, undecodable bytes are leftovers from before the connection.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(garbled(), clock.at(0));
    assert_eq!(counters(&engine).garbled, 0, "before any connect");
    engine.handle(connected(), clock.at(1));
    engine.handle(disconnected("cable pulled"), clock.at(2));
    engine.handle(garbled(), clock.at(3));
    assert_eq!(counters(&engine).garbled, 0, "after a disconnect");
}

#[test]
fn engine_counts_garbled_frame_when_link_is_up() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    engine.handle(garbled(), clock.at(1));
    engine.handle(garbled(), clock.at(2));
    assert_eq!(counters(&engine).garbled, 2);
}

#[test]
fn engine_ignores_garbled_frame_when_bridge_is_incompatible() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    engine.handle(incompatible(), clock.at(1));
    engine.handle(garbled(), clock.at(2));
    assert_eq!(counters(&engine).garbled, 0);
}

#[test]
fn engine_reports_lag_peak_once_when_backlog_drains() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    // Live: a second on both clocks.
    engine.handle(
        beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 1_000_000),
        clock.at_ms(1_000),
    );
    // Then three seconds of bridge time inside 3 ms of host time.
    for i in 1..=3u32 {
        engine.handle(
            beat_at(NODE, 1 + i, 0, Capabilities::here(Board::Esp32c5), 1_000_000 + i * 1_000_000),
            clock.at_ms(1_000 + u64::from(i)),
        );
    }
    // Caught up again.
    engine.handle(
        beat_at(NODE, 5, 0, Capabilities::here(Board::Esp32c5), 4_100_000),
        clock.at_ms(2_000),
    );

    let sample = || Event::HostSample(HostSample::default());
    let first = host_status(&engine.handle(sample(), clock.at(3)));
    assert_eq!(first.lag_peak_us, 3_000_000 - 3_000, "three seconds ahead, less 3 ms waited");
    let second = host_status(&engine.handle(sample(), clock.at(8)));
    assert_eq!(second.lag_peak_us, 0, "the peak starts again with each row");
}

#[test]
fn engine_reports_lag_peak_from_before_reconnect_when_no_sample_came_between() {
    // The peak is the sample interval's, not the connection's: a link that drops while the host
    // is behind still leaves its lag in the next row.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(
        beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 1_000_000),
        clock.at_ms(1_000),
    );
    // Three seconds of bridge time inside a millisecond of host time.
    engine.handle(
        beat_at(NODE, 2, 0, Capabilities::here(Board::Esp32c5), 4_000_000),
        clock.at_ms(1_001),
    );

    engine.handle(disconnected("unplugged"), clock.at(2));
    engine.handle(connected(), clock.at(3));

    let sample = || Event::HostSample(HostSample::default());
    let first = host_status(&engine.handle(sample(), clock.at(4)));
    assert_eq!(first.lag_peak_us, 3_000_000 - 1_000, "three seconds ahead, less 1 ms waited");
    let second = host_status(&engine.handle(sample(), clock.at(9)));
    assert_eq!(second.lag_peak_us, 0, "the new connection starts caught up");
}

#[test]
fn engine_reports_no_lag_peak_when_only_connected() {
    // A connection starts caught up, and nothing measured since says otherwise.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    let row = host_status(&engine.handle(Event::HostSample(HostSample::default()), clock.at(5)));
    assert_eq!(row.lag_peak_us, 0);

    engine.handle(disconnected("unplugged"), clock.at(6));
    engine.handle(connected(), clock.at(7));
    // The first record after a connect has nothing to be timed against.
    engine.handle(stray(0), clock.at(7));
    let row = host_status(&engine.handle(Event::HostSample(HostSample::default()), clock.at(10)));
    assert_eq!(row.lag_peak_us, 0);
}

// ---------------------------------------------------------------------------
// Adoption: the heartbeat's own epoch, read against the bridge's plan.
// ---------------------------------------------------------------------------

#[test]
fn engine_ignores_epoch_when_heartbeat_replayed() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    holding_share(&mut engine, &clock, NODE, 7, 10);
    assert!(view_of(&engine, NODE, clock.at(10)).adopted);

    // A heartbeat replayed out of the bridge's backlog: its own clock jumps far
    // ahead of the host's, the tell that it is history. It reports
    // epoch 0 -- what a reboot would say -- but it is history, not now, and
    // must not be believed.
    let batch = engine.handle(
        beat_at(NODE, 4, 0, Capabilities::here(Board::Esp32c5), 1_000_000),
        clock.at_ms(10_002),
    );
    assert!(batch.urgent.is_empty(), "the host sends nodes nothing");

    let node = engine.nodes().next().expect("the node");
    assert_eq!(node.reboots, 0, "a replayed heartbeat is not a reboot");
    assert!(
        view_of(&engine, NODE, clock.at(10)).adopted,
        "held_epoch still says what the live heartbeat said"
    );
}

#[test]
fn engine_counts_one_reboot_when_replay_then_live_both_show_it() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 7, false)]), clock.at(1));
    engine.handle(heartbeat_holding(NODE, 3, 7), clock.at(10));
    assert!(view_of(&engine, NODE, clock.at(10)).adopted);

    // Replayed out of the backlog (a huge rx_us jump against a tiny host-time
    // one) and its counter is behind the one already seen: a reboot on its
    // own, and this alone must not also wait for an epoch to say so.
    engine.handle(
        beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 1_000_000),
        clock.at_ms(10_002),
    );
    assert_eq!(engine.nodes().next().expect("the node").reboots, 1);

    // The next heartbeat is live and reports epoch 0 too -- the same reboot's
    // first live word on it, not a second reboot. `held_epoch` has to have
    // been cleared already by the replayed one above, or this looks like the
    // node forgetting a second, different epoch.
    engine.handle(
        beat_at(NODE, 2, 0, Capabilities::here(Board::Esp32c5), 1_050_000),
        clock.at_ms(10_102),
    );
    assert_eq!(engine.nodes().next().expect("the node").reboots, 1, "one reboot, not two");
}

#[test]
fn engine_counts_reboot_when_node_holding_live_share_reports_epoch_zero() {
    // The counter keeps climbing; only the epoch says the node forgot everything, which the
    // counter check alone would miss.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    holding_share(&mut engine, &clock, NODE, 7, 1);

    engine.handle(heartbeat_holding(NODE, 2, 0), clock.at(2));

    let node = engine.nodes().next().expect("the node");
    assert_eq!(node.reboots, 1, "the plan still gives it a share, so the epoch says it reset");
    assert!(!view_of(&engine, NODE, clock.at(2)).adopted);
}

#[test]
fn engine_counts_no_reboot_when_node_holding_live_share_turns_its_radio_off() {
    // It drops its share itself, ahead of the bridge's cut, so its epoch 0 is no restart.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    holding_share(&mut engine, &clock, NODE, 7, 1);

    engine.handle(beat_at(NODE, 2, 0, radio_off_capabilities(), 0), clock.at(2));

    assert_eq!(engine.nodes().next().expect("the node").reboots, 0);
    assert!(!view_of(&engine, NODE, clock.at(2)).adopted);
}

#[test]
fn engine_counts_no_reboot_when_stopped_node_reports_epoch_zero() {
    // A stop idles every node at epoch 0. The bridge's report says so first, so a stopped
    // fleet is not read as a fleet of reboots.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    holding_share(&mut engine, &clock, NODE, 7, 1);

    engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(2));
    engine.handle(heartbeat_holding(NODE, 2, 0), clock.at(2));

    assert_eq!(engine.nodes().next().expect("the node").reboots, 0);
}

#[test]
fn engine_counts_no_reboot_when_withdrawn_node_reports_epoch_zero() {
    // A node the plan leaves out, Bluetooth gone to another, is stopped too.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    holding_share(&mut engine, &clock, NODE, 7, 1);

    engine.handle(fleet(ScanMode::Wifi, &[(OTHER, 8, false)]), clock.at(2));
    engine.handle(heartbeat_holding(NODE, 2, 0), clock.at(2));

    assert_eq!(engine.nodes().next().expect("the node").reboots, 0);
}

#[test]
fn engine_counts_no_reboot_when_node_reports_epoch_zero_across_stop_then_start() {
    // A run that finds the bridge scanning stops and restarts it. The report with the new share
    // is a priority frame, so the node's heartbeat at 0, between the Stop and the new Assign,
    // follows it.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    holding_share(&mut engine, &clock, NODE, 7, 1);

    engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(2));
    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 9, false)]), clock.at(2));
    engine.handle(heartbeat_holding(NODE, 2, 0), clock.at(3));

    assert_eq!(engine.nodes().next().expect("the node").reboots, 0);
    engine.handle(heartbeat_holding(NODE, 3, 9), clock.at(4));
    assert!(view_of(&engine, NODE, clock.at(4)).adopted);
}

#[test]
fn engine_counts_no_reboot_when_redealt_member_reports_epoch_zero() {
    // A member the bridge timed out is withdrawn and stopped, then dealt a new share when it
    // heartbeats again.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    holding_share(&mut engine, &clock, NODE, 7, 1);

    engine.handle(fleet(ScanMode::Wifi, &[(OTHER, 8, false)]), clock.at(2));
    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 9, false), (OTHER, 10, false)]), clock.at(3));
    engine.handle(heartbeat_holding(NODE, 2, 0), clock.at(3));

    assert_eq!(engine.nodes().next().expect("the node").reboots, 0);
}

#[test]
fn engine_counts_reboot_when_counter_falls_across_stop_then_start() {
    // The epoch says nothing across a re-deal, but a falling counter still does.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 7, false)]), clock.at(1));
    engine.handle(heartbeat_holding(NODE, 5, 7), clock.at(1));

    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 9, false)]), clock.at(2));
    engine.handle(heartbeat_holding(NODE, 1, 0), clock.at(3));

    assert_eq!(engine.nodes().next().expect("the node").reboots, 1);
}

#[test]
fn engine_mirrors_shares_into_snapshot_when_bridge_reports_its_plan() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(1));
    assert!(view_of(&engine, NODE, clock.at(1)).share.is_none(), "no plan yet");

    engine
        .handle(fleet(ScanMode::WifiBluetooth, &[(NODE, 3, false), (OTHER, 4, true)]), clock.at(2));

    let node = view_of(&engine, NODE, clock.at(2));
    let share = node.share.expect("a share");
    assert_eq!((share.slot, share.epoch, share.ble), (slot_of(NODE), 3, false));
    assert!(!node.adopted, "its heartbeat has not said it holds it");
    assert!(view_of(&engine, OTHER, clock.at(2)).share.is_some_and(|share| share.ble));
}

#[test]
fn engine_marks_adopted_when_heartbeat_holds_share_epoch() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 3, false)]), clock.at(2));
    assert!(!view_of(&engine, NODE, clock.at(2)).adopted);

    engine.handle(heartbeat_holding(NODE, 2, 4), clock.at(3));
    assert!(!view_of(&engine, NODE, clock.at(3)).adopted, "another epoch is not the share");

    engine.handle(heartbeat_holding(NODE, 3, 3), clock.at(4));
    assert!(view_of(&engine, NODE, clock.at(4)).adopted);
}

#[test]
fn engine_clears_mirror_when_link_connects() {
    // A plan is the bridge life's that sent it, so a new connection waits for the next.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    engine.handle(heartbeat_holding(NODE, 1, 3), clock.at(1));
    let mut unreachable = Report {
        mode: ScanMode::Wifi,
        pool: ChannelPool::default(),
        shares: Default::default(),
        unreachable: ChannelSet::from_bits(0b11),
    };
    let share =
        Share { slot: slot_of(NODE), epoch: 3, ble: false, channels: ChannelSet::from_bits(4) };
    unreachable.shares.push(share).expect("room");
    engine.handle(Event::Link(LinkEvent::Message(BridgeToHost::Fleet(unreachable))), clock.at(1));
    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert_eq!(snapshot.unreachable.len(), 2);
    assert!(view_of(&engine, NODE, clock.at(1)).adopted);

    engine.handle(connected(), clock.at(2));

    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert!(snapshot.unreachable.is_empty());
    let node = view_of(&engine, NODE, clock.at(2));
    assert!(node.share.is_none() && !node.adopted);
}

// ---------------------------------------------------------------------------
// Starting and stopping the bridge's scan: a run starts it once, on its first
// connection, in the run's scan type, and the operator stops it.
// ---------------------------------------------------------------------------

/// An engine that drives a capture, connected to a bridge that has not answered yet.
fn capture(clock: &Clock) -> FleetEngine {
    capture_in(false, clock)
}

/// [`capture`], in the scan type `start_bluetooth` picks.
fn capture_in(start_bluetooth: bool, clock: &Clock) -> FleetEngine {
    let config = EngineConfig { auto_start: true, start_bluetooth, ..EngineConfig::default() };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine
}

/// The scan commands in `batch`, in order.
pub(crate) fn scans(batch: &ActionBatch) -> Vec<HostToBridge> {
    batch
        .urgent
        .iter()
        .filter(|cmd| matches!(cmd, HostToBridge::StartScan { .. } | HostToBridge::StopScan))
        .cloned()
        .collect()
}

#[test]
fn engine_starts_wifi_when_first_status_says_stopped() {
    let clock = Clock::new();
    let mut engine = capture(&clock);

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
    assert!(batch.bulk.contains(&HostToBridge::GetStatus), "and asks for the status showing it");
    let again = engine.handle(scan_status(ScanMode::Wifi), clock.at(2));
    assert!(scans(&again).is_empty(), "started once");
}

#[test]
fn engine_stops_then_restarts_when_first_status_says_scanning_run_scan_type() {
    // Found scanning, left so by a run that did not quit cleanly: stopped first, so every
    // node's dedup ring is emptied for this capture, even in the type the run wants.
    for (mode, bluetooth) in [(ScanMode::Wifi, false), (ScanMode::WifiBluetooth, true)] {
        let clock = Clock::new();
        let mut engine = capture_in(bluetooth, &clock);

        let batch = engine.handle(scan_status(mode), clock.at(1));
        assert_eq!(scans(&batch), [HostToBridge::StopScan], "{mode:?}");

        // Not until the bridge says it stopped: a start reaching it first would replace the stop.
        // A `Status` still scanning asks for the stop again.
        let batch = engine.handle(scan_status(mode), clock.at(2));
        assert_eq!(scans(&batch), [HostToBridge::StopScan], "{mode:?}: still scanning");
        let batch = engine.handle(fleet(mode, &[]), clock.at(2));
        assert!(scans(&batch).is_empty(), "{mode:?}");

        let batch = engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(3));
        assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth }], "{mode:?}");
        // The `Status` asked for behind the stop still says stopped. It draws one duplicate
        // start, which the bridge's core takes as a no-op, and once the bridge says it scans,
        // nothing more.
        let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(3));
        assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth }], "{mode:?}");
        let batch = engine.handle(scan_status(mode), clock.at(4));
        assert!(scans(&batch).is_empty(), "{mode:?}: started");
    }
}

/// [`capture`] with its scan started on Wi-Fi.
fn scanning_capture(clock: &Clock) -> FleetEngine {
    scanning_capture_in(false, clock)
}

/// [`capture_in`] with its scan started in the scan type `bluetooth` picks.
fn scanning_capture_in(bluetooth: bool, clock: &Clock) -> FleetEngine {
    let mut engine = capture_in(bluetooth, clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    let mode = if bluetooth { ScanMode::WifiBluetooth } else { ScanMode::Wifi };
    engine.handle(scan_status(mode), clock.at(2));
    engine
}

#[test]
fn engine_adopts_bridge_mode_when_link_reconnects_to_scanning_bridge() {
    let clock = Clock::new();
    let mut engine = scanning_capture(&clock);

    engine.handle(disconnected("unplugged"), clock.at(3));
    let batch = engine.handle(connected(), clock.at(4));
    assert!(scans(&batch).is_empty());
    let batch = engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(5));
    assert!(scans(&batch).is_empty(), "the scan the run started is left alone");
    assert_eq!(engine.scan(), Some(ScanMode::WifiBluetooth));

    // Its mode is the one the run wants from here: a reset restarts it with Bluetooth.
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(6));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
}

/// A watch's engine, connected: it starts nothing, and stops a scan it finds running.
fn watching(clock: &Clock) -> FleetEngine {
    let config = EngineConfig { stop_found_scan: true, ..EngineConfig::default() };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine
}

#[test]
fn engine_stops_scan_when_watch_finds_bridge_scanning() {
    for mode in [ScanMode::Wifi, ScanMode::WifiBluetooth] {
        let clock = Clock::new();
        let mut engine = watching(&clock);

        let batch = engine.handle(scan_status(mode), clock.at(1));

        assert_eq!(scans(&batch), [HostToBridge::StopScan], "{mode:?}");
        assert!(batch.bulk.contains(&HostToBridge::GetStatus), "{mode:?}: the answer asked for");
    }
}

#[test]
fn engine_leaves_scan_when_it_starts_after_watch_found_bridge_stopped() {
    let clock = Clock::new();
    let mut engine = watching(&clock);
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    assert!(scans(&batch).is_empty());

    // Started from elsewhere, a phone's session or another host, on the same connection.
    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(2));

    assert!(scans(&batch).is_empty(), "only a connection's first `Status` decides");
}

#[test]
fn engine_stops_scan_again_when_watch_reconnects_to_scanning_bridge() {
    let clock = Clock::new();
    let mut engine = watching(&clock);
    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(1));
    assert_eq!(scans(&batch), [HostToBridge::StopScan]);
    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(2));
    assert!(scans(&batch).is_empty(), "once per connection");

    // The stop was lost with the link, and the bridge scans on.
    engine.handle(disconnected("unplugged"), clock.at(3));
    engine.handle(connected(), clock.at(4));
    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(5));

    assert_eq!(scans(&batch), [HostToBridge::StopScan]);
}

#[test]
fn engine_leaves_scan_when_not_watching() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(1));

    assert!(scans(&batch).is_empty(), "`status`, `sniff` and `pool` look without stopping");
}

#[test]
fn engine_resends_stop_when_status_still_scanning_while_stopping() {
    // The startup stop was lost on a live link: every later `Status` still says scanning.
    let clock = Clock::new();
    let mut engine = capture(&clock);
    engine.handle(scan_status(ScanMode::Wifi), clock.at(1));

    for at in 2..5 {
        let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(at));
        assert_eq!(batch.urgent, [HostToBridge::StopScan], "one per Status");
        assert!(batch.bulk.is_empty(), "the next poll asks");
    }
    let batch = engine.handle(fleet(ScanMode::Wifi, &[]), clock.at(5));
    assert!(scans(&batch).is_empty(), "a report draws no resend");

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(6));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_resends_bluetooth_start_when_status_after_start_names_wifi() {
    // The start may have been lost on the link: a later `Status` still says Wi-Fi.
    let clock = Clock::new();
    let mut engine = capture_in(true, &clock);
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);

    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(3));
    assert_eq!(batch.urgent, [HostToBridge::StartScan { bluetooth: true }]);
    assert!(batch.bulk.is_empty(), "the next poll asks");
    let batch = engine.handle(fleet(ScanMode::Wifi, &[]), clock.at(3));
    assert!(scans(&batch).is_empty(), "a report draws no resend");

    // Bluetooth is still what the run wants: a reset restarts it so.
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(4));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
    let batch = engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(5));
    assert!(scans(&batch).is_empty());
}

#[test]
fn engine_resends_start_when_status_after_reconnect_names_another_mode() {
    let clock = Clock::new();
    let mut engine = scanning_capture(&clock);
    engine.handle(disconnected("unplugged"), clock.at(3));
    engine.handle(connected(), clock.at(4));
    // A report ahead of the first `Status` adopts nothing.
    let batch = engine.handle(fleet(ScanMode::WifiBluetooth, &[]), clock.at(5));
    assert!(scans(&batch).is_empty());
    let batch = engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(5));
    assert!(scans(&batch).is_empty(), "the reconnect's first Status is adopted");

    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(6));
    assert_eq!(batch.urgent, [HostToBridge::StartScan { bluetooth: true }]);
}

#[test]
fn engine_restarts_scan_in_wanted_mode_when_bridge_reports_stopped_mid_run() {
    // The P4 boots stopped and keeps no mode, and the CH343 often holds the connection through
    // its reset, so a stopped mode is the only sign.
    for via_fleet in [false, true] {
        for bluetooth in [false, true] {
            let clock = Clock::new();
            let mut engine = scanning_capture_in(bluetooth, &clock);

            let stopped = if via_fleet {
                fleet(ScanMode::Stopped, &[])
            } else {
                scan_status(ScanMode::Stopped)
            };
            let batch = engine.handle(stopped, clock.at(4));

            let case = format!("via_fleet={via_fleet} bluetooth={bluetooth}");
            assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth }], "{case}");
            assert!(batch.bulk.contains(&HostToBridge::GetStatus), "{case}");
        }
    }
}

#[test]
fn engine_restarts_scan_when_link_reconnects_to_stopped_bridge() {
    let clock = Clock::new();
    let mut engine = scanning_capture(&clock);
    engine.handle(disconnected("unplugged"), clock.at(3));
    let batch = engine.handle(connected(), clock.at(4));
    assert!(scans(&batch).is_empty(), "nothing before the device says");

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(5));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_resends_stop_when_link_reconnects_while_stopping() {
    // The stop may have been lost with the link, and the start waits on it.
    let clock = Clock::new();
    let mut engine = capture(&clock);
    engine.handle(scan_status(ScanMode::Wifi), clock.at(1));

    let batch = engine.handle(connected(), clock.at(2));
    assert_eq!(scans(&batch), [HostToBridge::StopScan]);
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(3));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_starts_nothing_when_auto_start_is_off() {
    // `status`, `sniff`, `pool` and `update-nodes` look at a fleet without starting it.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    for mode in [ScanMode::Stopped, ScanMode::Wifi, ScanMode::Stopped] {
        let batch = engine.handle(scan_status(mode), clock.at(1));
        assert!(scans(&batch).is_empty(), "{mode:?}");
    }
    assert!(!engine.drives_capture());
}

#[test]
fn engine_starts_bluetooth_scan_when_config_picks_it_and_bridge_is_stopped() {
    let clock = Clock::new();
    let mut engine = capture_in(true, &clock);

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
}

#[test]
fn engine_restarts_scan_in_run_scan_type_when_device_found_stopped() {
    // The run's type, picked at its start, is the one a device that reset mid-run comes back in.
    for bluetooth in [false, true] {
        let clock = Clock::new();
        let mut engine = capture_in(bluetooth, &clock);
        let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
        assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth }], "{bluetooth}");
        let mode = if bluetooth { ScanMode::WifiBluetooth } else { ScanMode::Wifi };
        let batch = engine.handle(scan_status(mode), clock.at(2));
        assert!(scans(&batch).is_empty(), "{bluetooth}: started");

        let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(3));

        assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth }], "{bluetooth}");
    }
}

#[test]
fn engine_starts_in_run_scan_type_when_device_found_scanning_other_type() {
    // The run's type outranks the one an earlier run left, in either direction.
    for (bluetooth, found) in [(false, ScanMode::WifiBluetooth), (true, ScanMode::Wifi)] {
        let clock = Clock::new();
        let mut engine = capture_in(bluetooth, &clock);

        let batch = engine.handle(scan_status(found), clock.at(1));
        assert_eq!(scans(&batch), [HostToBridge::StopScan], "{found:?}");
        let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(2));
        assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth }], "{found:?}");
    }
}

#[test]
fn engine_holds_picked_mode_through_fix_wait_when_config_picks_bluetooth() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture_in(true, &gps, &clock);

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    assert!(scans(&batch).is_empty(), "the start waits for a fix");
    let batch = engine.handle(Event::Command(Command::StartWithoutFix), clock.at(2));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
}

#[test]
fn engine_leaves_scan_stopped_when_operator_stopped_it() {
    let clock = Clock::new();
    let mut engine = capture(&clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(2));

    let batch = engine.handle(Event::Command(Command::StopScan), clock.at(3));
    assert_eq!(batch.urgent, [HostToBridge::StopScan]);
    assert_eq!(batch.bulk, [HostToBridge::GetStatus]);

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(4));
    assert!(scans(&batch).is_empty(), "stopped stays stopped");
    let batch = engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(5));
    assert!(scans(&batch).is_empty(), "a report says the same, and restarts nothing");
}

#[test]
fn engine_sends_stop_without_restart_when_stop_scan_commanded_during_startup() {
    let clock = Clock::new();
    let mut engine = capture(&clock);
    engine.handle(scan_status(ScanMode::Wifi), clock.at(1));
    engine.handle(Event::Command(Command::StopScan), clock.at(2));

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(3));
    assert!(scans(&batch).is_empty(), "the operator's stop wins over the run's restart");
}

#[test]
fn engine_records_bluetooth_slot_and_node_when_status_reports_pick() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(1));

    BRIDGE_BLE.set(Some(slot_of(OTHER)));
    engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(2));

    let settings = engine.capture_settings();
    assert_eq!((settings.ble_slot, settings.ble_node), (Some(slot_of(OTHER)), Some(OTHER)));
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert_eq!(
        (snapshot.scan, snapshot.ble_slot),
        (Some(ScanMode::WifiBluetooth), Some(slot_of(OTHER)))
    );
}

#[test]
fn engine_reports_no_bluetooth_node_when_bluetooth_slot_has_not_heartbeated() {
    // The slot's batches give it a row, but only a heartbeat names the board in it.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(observation(OTHER, "AA:BB:CC:DD:EE:FF", -60), clock.at(1));

    BRIDGE_BLE.set(Some(slot_of(OTHER)));
    engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(2));

    let settings = engine.capture_settings();
    assert_eq!((settings.ble_slot, settings.ble_node), (Some(slot_of(OTHER)), None));
}

/// The share rows a batch records.
fn share_rows(batch: &ActionBatch) -> Vec<ShareChange> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Share(share) => Some(*share),
            _ => None,
        })
        .collect()
}

#[test]
fn engine_records_assignment_row_when_share_changes() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(1));

    // The first report: every share is a change from nothing.
    let batch =
        engine.handle(fleet(ScanMode::Wifi, &[(NODE, 1, false), (OTHER, 2, false)]), clock.at(2));
    let rows = share_rows(&batch);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        ShareChange {
            rx_at_ms: clock.at(2).unix_ms,
            slot: slot_of(NODE),
            epoch: 1,
            channels: ChannelSet::from_bits(1),
            ble: false,
        }
    );

    // OTHER takes the Bluetooth scan under a new epoch; NODE's share stands.
    let batch = engine
        .handle(fleet(ScanMode::WifiBluetooth, &[(NODE, 1, false), (OTHER, 3, true)]), clock.at(3));
    let rows = share_rows(&batch);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!((rows[0].slot, rows[0].epoch, rows[0].ble), (slot_of(OTHER), 3, true));
    assert_eq!(rows[0].channels, ChannelSet::empty());
}

#[test]
fn engine_records_nothing_when_report_repeats_unchanged_shares() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 1, false)]), clock.at(2));

    let batch = engine.handle(fleet(ScanMode::Wifi, &[(NODE, 1, false)]), clock.at(3));
    assert!(share_rows(&batch).is_empty());

    // A reconnect to the same plan changes no share either.
    engine.handle(connected(), clock.at(4));
    let batch = engine.handle(fleet(ScanMode::Wifi, &[(NODE, 1, false)]), clock.at(5));
    assert!(share_rows(&batch).is_empty(), "compared against the report before the disconnect");
}

#[test]
fn engine_records_withdrawn_row_when_share_leaves_report() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(fleet(ScanMode::Wifi, &[(NODE, 1, false)]), clock.at(2));

    let batch = engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(3));
    assert_eq!(
        share_rows(&batch),
        vec![ShareChange::withdrawn(clock.at(3).unix_ms, slot_of(NODE))]
    );
    let batch = engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(4));
    assert!(share_rows(&batch).is_empty(), "a withdrawn share is recorded once");
}

#[test]
fn engine_records_assignment_row_when_slot_has_not_heartbeated() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    // The P4 heard a heartbeat this host has not read yet. The row names the slot, and the
    // heartbeat that follows names the node.
    let batch = engine.handle(fleet(ScanMode::Wifi, &[(NODE, 1, false)]), clock.at(2));
    assert_eq!(share_rows(&batch).iter().map(|row| row.slot).collect::<Vec<_>>(), [slot_of(NODE)]);
}

#[test]
fn engine_records_scan_mode_in_capture_settings_when_bridge_reports_it() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    assert_eq!(engine.capture_settings().mode, None, "nothing reported yet");

    engine.handle(scan_status(ScanMode::Wifi), clock.at(1));
    assert_eq!(engine.capture_settings().mode, Some(ScanMode::Wifi));

    engine.handle(Event::Command(Command::StopScan), clock.at(2));
    engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(3));
    assert_eq!(engine.capture_settings().mode, Some(ScanMode::Stopped));
}

/// The default topology timeout, in whole seconds: the tests about it count from this.
fn timeout_s() -> u64 {
    EngineConfig::default().topology_timeout.as_secs()
}

/// Whether the engine has marked `mac` as gone from the fleet.
fn departed(engine: &FleetEngine, mac: Mac) -> bool {
    engine.nodes().find(|node| node.slot == slot_of(mac)).expect("the node").departed
}

#[test]
fn engine_marks_node_departed_when_silent_past_topology_timeout() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));

    let t = timeout_s();
    engine.handle(Event::Tick, clock.at(t));
    assert!(!departed(&engine, NODE), "a second short of the timeout is inside it");
    engine.handle(Event::Tick, clock.at(t + 2));
    assert!(departed(&engine, NODE));

    // Its next heartbeat brings it back.
    engine.handle(heartbeat(NODE, 2), clock.at(t + 10));
    assert!(!departed(&engine, NODE));
}

/// The snapshot's row for `mac`.
fn view_of(engine: &FleetEngine, mac: Mac, now: Now) -> NodeView {
    let snapshot = engine.snapshot(now, StoreStats::default());
    snapshot.nodes.into_iter().find(|view| view.state.slot == slot_of(mac)).expect("the node")
}

#[test]
fn engine_marks_node_off_bus_when_status_shows_slot_absent() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(1));
    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert_eq!(snapshot.assignable, 2);

    engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(2));

    // On that `Status`, with no tick between and the node's heartbeat well inside the timeout.
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert_eq!((snapshot.alive, snapshot.assignable), (1, 1));
    let gone = view_of(&engine, NODE, clock.at(2));
    assert!(!gone.alive && !gone.on_bus && !gone.assignable, "{gone:?}");
}

#[test]
fn engine_marks_node_on_bus_when_heartbeat_follows_absent_status() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(1));
    engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(2));

    // Plugged back in: its next heartbeat is newer than the `Status` that missed it.
    engine.handle(heartbeat(NODE, 2), clock.at(3));

    let snapshot = engine.snapshot(clock.at(3), StoreStats::default());
    assert_eq!(snapshot.assignable, 2);
    let back = view_of(&engine, NODE, clock.at(3));
    assert!(back.alive && back.on_bus && back.assignable, "{back:?}");
}

#[test]
fn engine_keeps_node_off_bus_when_slot_returns_without_heartbeat() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(1));
    engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(2));

    // Its slot answers again, but no heartbeat has said which node is there or what it holds: a
    // rebooting node, or another one pushed into the socket.
    engine.handle(pool_status(ChannelPool::Us), clock.at(7));
    let snapshot = engine.snapshot(clock.at(7), StoreStats::default());
    assert_eq!(snapshot.assignable, 1);
    assert!(!view_of(&engine, NODE, clock.at(7)).on_bus);

    engine.handle(heartbeat(NODE, 2), clock.at(8));
    let snapshot = engine.snapshot(clock.at(8), StoreStats::default());
    assert_eq!(snapshot.assignable, 2);
    assert!(view_of(&engine, NODE, clock.at(8)).on_bus);
}

#[test]
fn engine_decides_membership_by_heartbeats_when_no_status_has_arrived() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(1));

    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert_eq!((snapshot.alive, snapshot.assignable), (2, 2));
    assert!(snapshot.nodes.iter().all(|view| view.on_bus), "nothing has said otherwise");
    // Past the timeout, heartbeats alone still decide.
    let snapshot = engine.snapshot(clock.at(1 + timeout_s()), StoreStats::default());
    assert_eq!(snapshot.alive, 0);
}

#[test]
fn engine_marks_present_node_unassignable_when_heartbeats_stop_for_topology_timeout() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    let t = timeout_s();
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    // A node that answers the bus but has stopped heartbeating: its slot stays present.
    for (counter, at) in (1..).zip((1..=t + 1).step_by(5)) {
        engine.handle(heartbeat(OTHER, counter), clock.at(at));
        engine.handle(pool_status(ChannelPool::Us), clock.at(at));
    }

    engine.handle(Event::Tick, clock.at(t));
    let snapshot = engine.snapshot(clock.at(t), StoreStats::default());
    assert_eq!(snapshot.assignable, 2, "a second short is inside it");
    engine.handle(Event::Tick, clock.at(t + 1));
    let snapshot = engine.snapshot(clock.at(t + 1), StoreStats::default());
    assert_eq!(snapshot.assignable, 1);
    let silent = view_of(&engine, NODE, clock.at(t + 1));
    assert!(!silent.alive && silent.on_bus, "{silent:?}");
}

#[test]
fn engine_ignores_earlier_slot_mask_when_link_reconnects() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(2));
    assert!(!view_of(&engine, NODE, clock.at(2)).on_bus);

    // The bridge may have restarted meanwhile, so its old mask says nothing about now.
    engine.handle(disconnected("unplugged"), clock.at(3));
    engine.handle(connected(), clock.at(4));
    let view = view_of(&engine, NODE, clock.at(5));
    assert!(view.on_bus && view.alive, "{view:?}");

    engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(6));
    assert!(!view_of(&engine, NODE, clock.at(6)).on_bus, "a new `Status` applies");
}

#[test]
fn engine_logs_off_bus_reason_when_status_shows_node_slot_absent() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    // Departures are logged once the link has been up a whole timeout.
    let t = timeout_s();
    engine.handle(heartbeat(NODE, 2), clock.at(t - 5));

    let lines = Logs::during(|| {
        engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(t + 1));
        engine.handle(Event::Tick, clock.at(t + 1));
    });

    let left: Vec<&String> = lines.iter().filter(|line| line.contains("node left")).collect();
    assert_eq!(left.len(), 1, "logged once: {lines:?}");
    assert!(left[0].contains("reason=\"off bus\""), "{left:?}");
    assert!(left[0].contains("silent_ms=6000"), "{left:?}");
}

#[test]
fn engine_logs_second_off_bus_departure_when_node_returns_by_heartbeat_and_drops_again() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    let t = timeout_s();
    engine.handle(heartbeat(NODE, 1), clock.at(t - 5));

    let lines = Logs::during(|| {
        engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(t + 1));
        engine.handle(heartbeat(NODE, 2), clock.at(t + 5));
        engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(t + 10));
    });

    let named = |message: &str| lines.iter().filter(|line| line.contains(message)).count();
    assert_eq!(named("node left the fleet"), 2, "{lines:?}");
    assert_eq!(named("node returned"), 1, "{lines:?}");
    assert!(departed(&engine, NODE), "gone again");
}

#[test]
fn engine_marks_node_departed_when_silent_since_reconnect() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));

    // A port reopen announces the bridge too. The node says nothing for the whole
    // timeout after it, so it has gone.
    engine.handle(connected(), clock.at(2));
    engine.handle(Event::Tick, clock.at(2 + timeout_s()));
    assert!(departed(&engine, NODE));
}

#[test]
fn engine_keeps_node_undeparted_when_link_down() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));

    // An outage silences every node at once; that is not the node leaving.
    engine.handle(disconnected("unplugged"), clock.at(2));
    for at in 3..=63 {
        engine.handle(Event::Tick, clock.at(at));
        assert!(!departed(&engine, NODE), "at {at} s");
    }
    // Nor straight after the reconnect, before the node's next heartbeat has said
    // whether it is still there.
    engine.handle(connected(), clock.at(64));
    engine.handle(Event::Tick, clock.at(65));
    assert!(!departed(&engine, NODE));
}

// A host behind the bridge drains its queue as fast as USB will carry it, and every
// heartbeat in it is history (`docs/phase-4-findings.md`): the slot it names may be
// another node's now, and its epoch says what the node held then.
#[test]
fn engine_stores_heartbeats_as_replayed_when_read_behind_bridge() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);

    // Nine heartbeats a second apart on the bridge's clock, handed to the engine
    // two milliseconds apart on the host's, the first already a second behind.
    for beat in 0..9u32 {
        let batch = engine.handle(
            beat_at(
                NODE,
                beat + 1,
                0,
                Capabilities::here(Board::Esp32c5),
                1_000_000 + beat * 1_000_000,
            ),
            clock.at_ms(u64::from(beat) * 2),
        );
        assert!(!stored_live(&batch), "beat {beat} is stored as replayed");
    }

    // Admitted regardless: a stale heartbeat still says the node was alive and
    // what it is.
    assert_eq!(engine.nodes().count(), 1);
}

// Once the host reads live, the node's next heartbeat is the present again.
#[test]
fn engine_reads_live_when_heartbeat_follows_backlog() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);

    // A backlog, then the host catches up: it waits a full second of its own
    // clock for a record the bridge stamped a second later.
    for beat in 0..4u32 {
        engine.handle(
            beat_at(
                NODE,
                beat + 1,
                0,
                Capabilities::here(Board::Esp32c5),
                1_000_000 + beat * 1_000_000,
            ),
            clock.at_ms(u64::from(beat) * 2),
        );
    }

    let live = engine.handle(
        beat_at(NODE, 5, 0, Capabilities::here(Board::Esp32c5), 5_000_000),
        clock.at_ms(1_010),
    );
    assert!(stored_live(&live));
}

// A Bluetooth link delivers once per connection interval, so frames arrive in clumps that
// read as lag. Over Bluetooth a clump of 200 ms is jitter; over USB it is a backlog.
#[test]
fn engine_stores_heartbeat_live_when_bluetooth_clump_lags_under_its_threshold() {
    let clumped = |link| {
        let clock = Clock::new();
        let mut engine = engine(EngineConfig { link, ..EngineConfig::default() }, &clock);
        caught_up(&mut engine, &clock);
        // Four frames 50 ms apart on the bridge's clock, read a millisecond apart.
        for n in 1..4u32 {
            engine.handle(stray(n * 50_000), clock.at_ms(u64::from(n)));
        }
        let beat = engine.handle(
            beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 200_000),
            clock.at_ms(4),
        );
        stored_live(&beat)
    };
    assert!(clumped(Some(HostLink::Bluetooth)), "jitter over Bluetooth");
    assert!(!clumped(Some(HostLink::Usb)), "a backlog over USB");
    assert!(!clumped(None), "a simulated link reads as USB");
}

// An epoch a replayed heartbeat carries does not replace the one a live heartbeat reported:
// it says what the node held then.
#[test]
fn engine_keeps_held_epoch_when_heartbeat_replayed() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    let caps = Capabilities::here(Board::Esp32c5);
    let first = engine.handle(beat_at(NODE, 1, 5, caps, 1_000), clock.at_ms(1));
    assert!(stored_live(&first));

    let replayed = engine.handle(beat_at(NODE, 2, 9, caps, 2_000_000), clock.at_ms(2));

    assert!(!stored_live(&replayed), "read behind the device");
    assert_eq!(engine.nodes().next().expect("the node").held_epoch, Some(5));
}

/// Whether the one heartbeat stored in a batch was stored as live.
fn stored_live(batch: &ActionBatch) -> bool {
    let rows: Vec<bool> = batch
        .records
        .iter()
        .filter_map(|r| match r {
            Record::Heartbeat(h) => Some(h.live),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 1, "exactly one heartbeat row");
    rows[0]
}

// Nothing older than the connection reaches the engine: the bridge clears its queue
// when a host connects, and the transport drops what decodes ahead of `Ready`. So
// the first record after a connect is the present.
#[test]
fn engine_reads_live_when_first_heartbeat_follows_connect() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));

    let first = engine.handle(
        beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 560_000_000),
        clock.at_ms(10),
    );
    assert!(stored_live(&first), "stored as live");
    let row = host_status(&engine.handle(Event::HostSample(HostSample::default()), clock.at(2)));
    assert_eq!(row.lag_peak_us, 0, "nothing measured a lag");
}

// The two clocks jitter by microseconds. A connection that started behind by
// assumption stayed there on an 11 µs excess, and stored every heartbeat as replayed
// for seconds.
#[test]
fn engine_reads_live_when_bridge_elapsed_slightly_exceeds_host_elapsed_after_connect() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    engine.handle(stray(0), clock.at(0));

    let beat = engine
        .handle(beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 1_000_011), clock.at(1));
    assert!(stored_live(&beat));
}

#[test]
fn engine_stays_live_when_frame_stamp_precedes_the_one_before_it() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);

    // A frame stamped a few µs before the one ahead of it reads as no time on the
    // bridge's clock, not as a clock that ran 71 minutes ahead.
    engine.handle(stray(1_000_000), clock.at_ms(1_000));
    engine.handle(stray(999_990), clock.at_ms(1_000));
    let beat = engine.handle(
        beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 1_000_100),
        clock.at_ms(1_001),
    );

    assert!(stored_live(&beat));
    let row = host_status(&engine.handle(Event::HostSample(HostSample::default()), clock.at(2)));
    assert_eq!(row.lag_peak_us, 0, "nothing measured a lag");
}

/// Connected, then four heartbeats from [`NODE`] a second apart on the bridge's clock, read two
/// milliseconds apart: a backlog seconds deep. The last is stamped 4 s and read at 6 ms.
fn backlog(engine: &mut FleetEngine, clock: &Clock) {
    caught_up(engine, clock);
    for beat in 0..4u32 {
        let batch = engine.handle(
            beat_at(
                NODE,
                beat + 1,
                0,
                Capabilities::here(Board::Esp32c5),
                1_000_000 + beat * 1_000_000,
            ),
            clock.at_ms(u64::from(beat) * 2),
        );
        assert!(!stored_live(&batch), "beat {beat} is stored as replayed");
    }
}

#[test]
fn engine_keeps_backlog_when_frame_stamp_precedes_the_one_before_it() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    backlog(&mut engine, &clock);

    // A frame stamped a few µs before the last heartbeat says nothing about the queue.
    // The next record in it, 50 ms on, is still read seconds behind.
    engine.handle(stray(3_999_995), clock.at_ms(8));
    let beat = engine.handle(
        beat_at(OTHER, 1, 0, Capabilities::here(Board::Esp32c5), 4_050_000),
        clock.at_ms(10),
    );

    assert!(!stored_live(&beat), "read behind the device");
}

#[test]
fn engine_keeps_backlog_when_frames_share_a_stamp() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    backlog(&mut engine, &clock);

    // The P4 stamps every record of one transfer alike, so a repeated stamp is routine
    // and says nothing about the queue.
    engine.handle(stray(4_000_000), clock.at_ms(8));
    let beat = engine.handle(
        beat_at(OTHER, 1, 0, Capabilities::here(Board::Esp32c5), 4_050_000),
        clock.at_ms(10),
    );

    assert!(!stored_live(&beat), "read behind the device");
}

#[test]
fn engine_measures_lag_when_bridge_clock_wraps() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    // The connection's first record, a second before the bridge's clock wraps.
    engine.handle(stray(u32::MAX - 999_999), clock.at(0));

    // Three seconds of bridge time across the wrap, read a millisecond later.
    let beat = engine
        .handle(beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 2_000_000), clock.at_ms(1));

    assert!(!stored_live(&beat), "read behind the device");
    let row = host_status(&engine.handle(Event::HostSample(HostSample::default()), clock.at(2)));
    assert_eq!(row.lag_peak_us, 3_000_000 - 1_000, "three seconds ahead, less 1 ms waited");
}

// A spell behind the bridge does not outlive its connection: the next one starts
// caught up.
#[test]
fn engine_reads_live_when_link_reconnects_after_falling_behind() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    let behind = engine.handle(
        beat_at(NODE, 1, 0, Capabilities::here(Board::Esp32c5), 5_000_000),
        clock.at_ms(10),
    );
    assert!(!stored_live(&behind));

    engine.handle(disconnected("unplugged"), clock.at(10));
    engine.handle(connected(), clock.at(20));
    let fresh = engine.handle(
        beat_at(NODE, 2, 0, Capabilities::here(Board::Esp32c5), 600_000_000),
        clock.at_ms(20_010),
    );
    assert!(stored_live(&fresh));
}

// ---------------------------------------------------------------------------
// Waiting for a GPS fix: a run that waits holds its first start until a receiver has held a fix
// for `FIX_WAIT`, or the operator starts without one.
// ---------------------------------------------------------------------------

/// A sentence from a receiver with no fix.
const GGA_NO_FIX: &[u8] = b"$GPGGA,123520.00,4807.038,N,01131.000,E,0,00,,,M,,M,,*76";

/// [`capture`], waiting for a fix from `gps`.
fn fix_capture(gps: &Gps, clock: &Clock) -> FleetEngine {
    fix_capture_in(false, gps, clock)
}

/// [`fix_capture`], in the scan type `start_bluetooth` picks.
fn fix_capture_in(start_bluetooth: bool, gps: &Gps, clock: &Clock) -> FleetEngine {
    let config = EngineConfig {
        auto_start: true,
        start_bluetooth,
        wait_for_fix: true,
        position: chain(vec![Tier::receiver(gps.clone())]),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine
}

/// `gps` reporting a fix at each of `ms` on the test clock.
fn fixes(gps: &Gps, clock: &Clock, ms: impl IntoIterator<Item = u64>) {
    for ms in ms {
        gps.feed(GGA, clock.at_ms(ms).unix_ms);
    }
}

fn tick_at(engine: &mut FleetEngine, clock: &Clock, ms: u64) -> ActionBatch {
    engine.handle(Event::Tick, clock.at_ms(ms))
}

/// A fix at each of `ms`, each followed by a tick, as a receiver reporting and the runtime's
/// ticks interleave. The scan commands the ticks sent.
fn fixes_ticked(
    engine: &mut FleetEngine,
    gps: &Gps,
    clock: &Clock,
    ms: impl IntoIterator<Item = u64>,
) -> Vec<HostToBridge> {
    let mut sent = Vec::new();
    for ms in ms {
        fixes(gps, clock, [ms]);
        sent.extend(scans(&tick_at(engine, clock, ms)));
    }
    sent
}

fn awaiting_fix(engine: &FleetEngine, clock: &Clock) -> bool {
    engine.snapshot(clock.at(0), StoreStats::default()).awaiting_fix
}

#[test]
fn engine_holds_start_when_first_status_says_stopped_and_no_fix() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    assert!(scans(&batch).is_empty(), "{batch:?}");
    for ms in [1_250, 4_000, 60_000] {
        assert!(scans(&tick_at(&mut engine, &clock, ms)).is_empty());
    }
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(61));
    assert!(scans(&batch).is_empty(), "a later Status starts nothing either");
    assert!(awaiting_fix(&engine, &clock));
}

#[test]
fn engine_starts_scan_when_fix_held_for_fix_wait() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    assert!(fixes_ticked(&mut engine, &gps, &clock, [1_000, 2_000, 2_900]).is_empty(), "1.9 s");
    let sent = fixes_ticked(&mut engine, &gps, &clock, [3_000]);
    assert_eq!(sent, [HostToBridge::StartScan { bluetooth: false }]);
    assert!(!awaiting_fix(&engine, &clock));
    assert!(fixes_ticked(&mut engine, &gps, &clock, [4_000, 5_000]).is_empty(), "started once");
}

#[test]
fn engine_opens_fix_gate_when_feed_holds_fix_for_the_wait() {
    // A phone's location services, with no receiver in the chain.
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let config = EngineConfig {
        auto_start: true,
        wait_for_fix: true,
        position: chain(vec![Tier::fixes(feed.clone())]),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    let mut pushed_ticked = |ms: u64| {
        let at_ms = clock.at_ms(ms).unix_ms;
        let fix = LocationFix {
            lat: 37.7749,
            lon: -122.4194,
            alt_msl: None,
            accuracy_m: Some(8.0),
            at_ms,
            mock: false,
        };
        assert_eq!(feed.push(fix, at_ms), Pushed::Taken);
        scans(&tick_at(&mut engine, &clock, ms))
    };
    for ms in [1_000, 2_000, 2_900] {
        assert!(pushed_ticked(ms).is_empty(), "1.9 s at most");
    }
    assert_eq!(pushed_ticked(3_000), [HostToBridge::StartScan { bluetooth: false }]);
    assert!(!awaiting_fix(&engine, &clock));
}

#[test]
fn engine_opens_fix_gate_when_feed_holds_a_fix_run_and_bridge_lacks_gps() {
    // A phone's chain, on a bridge with no receiver: the phone's fixes alone open the gate.
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let config = EngineConfig {
        auto_start: true,
        wait_for_fix: true,
        position: phone_chain(&Gps::bridged(DEFAULT_MAX_AGE), &feed),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine.handle(no_gps_receiver(), clock.at(0));
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    let mut pushed_ticked = |ms: u64| {
        let at_ms = clock.at_ms(ms).unix_ms;
        assert_eq!(feed.push(phone_fix(at_ms), at_ms), Pushed::Taken);
        scans(&tick_at(&mut engine, &clock, ms))
    };
    for ms in [1_000, 2_000, 2_900] {
        assert!(pushed_ticked(ms).is_empty(), "1.9 s at most");
    }
    assert_eq!(pushed_ticked(3_000), [HostToBridge::StartScan { bluetooth: false }]);
    assert!(!awaiting_fix(&engine, &clock));
}

#[test]
fn engine_restarts_fix_count_when_no_fix_sentence_arrives_between_ticks() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    assert!(fixes_ticked(&mut engine, &gps, &clock, [1_000, 2_000]).is_empty());
    // A lost lock and a fix again, both before the next tick: the tick sees a new run.
    gps.feed(GGA_NO_FIX, clock.at_ms(2_500).unix_ms);
    let again = fixes_ticked(&mut engine, &gps, &clock, [3_000, 4_000, 4_900]);
    assert!(again.is_empty(), "the count began at 3 s");
    let sent = fixes_ticked(&mut engine, &gps, &clock, [5_000]);
    assert_eq!(sent, [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_holds_start_when_one_fix_goes_quiet() {
    // The chain would serve this fix for 5 s; a held fix needs reports within 1.5 s.
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    assert!(fixes_ticked(&mut engine, &gps, &clock, [1_000]).is_empty());
    for ms in [2_500, 3_000, 5_000] {
        assert!(scans(&tick_at(&mut engine, &clock, ms)).is_empty(), "at {ms} ms");
    }
    assert!(awaiting_fix(&engine, &clock));
}

#[test]
fn engine_starts_scan_when_wall_clock_steps_back_during_fix_wait() {
    // A Pi with no real-time clock steps its wall clock when NTP answers. The hold is timed on
    // the monotonic clock, so a step back neither stalls nor restarts it.
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    let stepped = |ms: u64| {
        let now = clock.at_ms(ms);
        Now { unix_ms: now.unix_ms - 300_000, ..now }
    };

    assert!(fixes_ticked(&mut engine, &gps, &clock, [1_000, 1_500]).is_empty());
    for ms in [2_000, 2_500] {
        gps.feed(GGA, stepped(ms).unix_ms);
        assert!(scans(&engine.handle(Event::Tick, stepped(ms))).is_empty(), "at {ms} ms");
    }
    gps.feed(GGA, stepped(3_000).unix_ms);
    let batch = engine.handle(Event::Tick, stepped(3_000));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_starts_scan_when_operator_starts_without_fix() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    let batch = engine.handle(Event::Command(Command::StartWithoutFix), clock.at(2));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
    assert!(batch.bulk.contains(&HostToBridge::GetStatus));
    assert!(!awaiting_fix(&engine, &clock));
    let batch = engine.handle(Event::Command(Command::StartWithoutFix), clock.at(3));
    assert!(scans(&batch).is_empty(), "nothing once the wait is over");
}

#[test]
fn engine_stops_scanning_bridge_at_once_and_starts_after_fix_when_waiting() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture_in(true, &gps, &clock);

    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(1));
    assert_eq!(scans(&batch), [HostToBridge::StopScan], "the stop does not wait");
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(2));
    assert!(scans(&batch).is_empty(), "the start does");

    let sent = fixes_ticked(&mut engine, &gps, &clock, [2_000, 3_000, 4_000]);
    assert_eq!(sent, [HostToBridge::StartScan { bluetooth: true }], "in the run's scan type");
}

#[test]
fn engine_starts_on_first_status_when_fix_held_before_connect() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);

    let sent = fixes_ticked(&mut engine, &gps, &clock, [0, 1_000, 2_000]);
    assert!(sent.is_empty(), "no Status yet");
    assert!(!awaiting_fix(&engine, &clock));
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(3));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_starts_nothing_when_operator_stops_during_fix_wait() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    engine.handle(Event::Command(Command::StopScan), clock.at(2));
    assert!(!awaiting_fix(&engine, &clock));
    assert!(fixes_ticked(&mut engine, &gps, &clock, [2_000, 3_000, 4_000]).is_empty());
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(5));
    assert!(scans(&batch).is_empty());
    let batch = engine.handle(Event::Command(Command::StartWithoutFix), clock.at(6));
    assert!(scans(&batch).is_empty());
}

#[test]
fn engine_starts_on_next_status_when_fix_gate_opens_while_link_down() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    engine.handle(disconnected("unplugged"), clock.at(2));

    let batch = engine.handle(Event::Command(Command::StartWithoutFix), clock.at(3));
    assert!(scans(&batch).is_empty(), "no link to send it on");
    engine.handle(connected(), clock.at(4));
    let batch = engine.handle(fleet(ScanMode::Stopped, &[]), clock.at(5));
    assert!(scans(&batch).is_empty(), "the start waits for a Status");
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(5));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_restarts_at_once_when_bridge_resets_after_fix_wait() {
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    engine.handle(Event::Command(Command::StartWithoutFix), clock.at(2));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(3));

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(4));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }], "no second wait");
}

/// [`fix_capture`], waiting for a fix from the bridge's receiver `gps`.
fn bridge_fix_capture(gps: &Gps, clock: &Clock, wait_for_fix: bool) -> (FleetEngine, ActionBatch) {
    let config = EngineConfig {
        auto_start: true,
        wait_for_fix,
        position: chain(vec![Tier::receiver(gps.clone())]),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    let batch = engine.handle(connected(), clock.at(0));
    (engine, batch)
}

#[test]
fn engine_writes_gps_sky_on_when_run_waits_for_fix() {
    // The modal is closed: the wait alone turns the sky on, for the log's search lines.
    let clock = Clock::new();
    let (mut engine, batch) = bridge_fix_capture(&Gps::bridged(DEFAULT_MAX_AGE), &clock, true);
    assert!(engine.gps_sky());
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, true)]);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));
    let poll = tick_at(&mut engine, &clock, 6_000);
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, true)]);
}

#[test]
fn engine_writes_gps_sky_off_with_start_when_fix_gate_opens() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, _) = bridge_fix_capture(&gps, &clock, true);
    engine.handle(scan_status(ScanMode::Stopped), clock.at(1));

    assert!(fixes_ticked(&mut engine, &gps, &clock, [1_000, 2_000]).is_empty());
    fixes(&gps, &clock, [3_000]);
    let batch = tick_at(&mut engine, &clock, 3_000);
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
    // In the gate's own batch, not at the next poll.
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);
    assert!(!engine.gps_sky());
    let poll = tick_at(&mut engine, &clock, 6_000);
    assert_eq!(gps_writes(&poll), [valset_rate(DEFAULT_RATE_HZ, false)]);
}

#[test]
fn engine_keeps_gps_sky_on_when_modal_closes_during_fix_wait() {
    let clock = Clock::new();
    let (mut engine, _) = bridge_fix_capture(&Gps::bridged(DEFAULT_MAX_AGE), &clock, true);
    engine.handle(Event::Command(Command::SetGpsSky(true)), clock.at(1));

    let batch = engine.handle(Event::Command(Command::SetGpsSky(false)), clock.at(2));
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, true)]);
    assert!(engine.gps_sky());
    // Once the wait ends, the closed modal decides.
    let batch = engine.handle(Event::Command(Command::StartWithoutFix), clock.at(3));
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);
}

#[test]
fn engine_writes_gps_sky_off_when_run_does_not_wait_for_fix() {
    let clock = Clock::new();
    let (mut engine, batch) = bridge_fix_capture(&Gps::bridged(DEFAULT_MAX_AGE), &clock, false);
    assert!(!engine.gps_sky());
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);

    let batch = engine.handle(Event::Command(Command::SetGpsSky(true)), clock.at(1));
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, true)]);
    let batch = engine.handle(Event::Command(Command::SetGpsSky(false)), clock.at(2));
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);
}

#[test]
fn engine_writes_gps_sky_off_when_operator_stops_during_fix_wait() {
    let clock = Clock::new();
    let (mut engine, _) = bridge_fix_capture(&Gps::bridged(DEFAULT_MAX_AGE), &clock, true);

    let batch = engine.handle(Event::Command(Command::StopScan), clock.at(1));
    assert_eq!(gps_writes(&batch), [valset_rate(DEFAULT_RATE_HZ, false)]);
    assert!(!engine.gps_sky());
}

#[test]
fn engine_reports_awaiting_fix_in_snapshot_when_waiting_from_start() {
    let clock = Clock::new();
    let waiting = EngineConfig { auto_start: true, wait_for_fix: true, ..EngineConfig::default() };
    let engine = FleetEngine::new(waiting.clone(), clock.at(0));
    assert!(awaiting_fix(&engine, &clock), "before any device connects");

    let looking = FleetEngine::new(EngineConfig { auto_start: false, ..waiting }, clock.at(0));
    assert!(!awaiting_fix(&looking, &clock), "an engine that starts nothing waits for nothing");
    assert!(!awaiting_fix(&capture(&clock), &clock), "off by default");
}

// ---------------------------------------------------------------------------
// Power cycles and fan duties: the bridge's to carry out, sent at once.
// ---------------------------------------------------------------------------

#[test]
fn engine_sends_power_cycle_at_once_when_operator_asks() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected_board(NODE, NodeBoard::Carrier14), clock.at(0));
    let slot = Slot::new(1, 0).expect("B1");

    let batch = engine.handle(Event::Command(Command::PowerCycle { slot }), clock.at(1));

    assert_eq!(batch.bulk, [HostToBridge::PowerCycle { slot }]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
}

#[test]
fn engine_sends_one_set_fan_and_a_status_poll_when_operator_sets_a_duty() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected_board(NODE, NodeBoard::Carrier14), clock.at(0));
    let duty = FanDuty::new(40).expect("in range");

    let batch = engine.handle(Event::Command(Command::SetFanDuty { duty }), clock.at(1));

    // The bridge sets the duty before it answers the poll, so the `Status` carries it.
    assert_eq!(batch.bulk, [HostToBridge::SetFan { duty }, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
    // The bridge keeps the duty, so nothing re-sends it.
    let later = engine.handle(Event::Tick, clock.at(30));
    assert!(!later.bulk.iter().any(|cmd| matches!(cmd, HostToBridge::SetFan { .. })));
}

#[test]
fn engine_sends_set_wardrive_esp_then_get_status_when_commanded() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(Event::Command(Command::SetWardriveEsp(true)), clock.at(1));

    // The bridge stores the setting before it answers the poll, so the `Status` carries it.
    assert_eq!(batch.bulk, [HostToBridge::SetWardriveEsp { on: true }, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
    // The bridge keeps the setting, so nothing re-sends it.
    let later = engine.handle(Event::Tick, clock.at(30));
    assert!(!later.bulk.iter().any(|cmd| matches!(cmd, HostToBridge::SetWardriveEsp { .. })));
}

/// A `Status` on the default pool with every slot present, reporting `wardrive_esp` as `on`.
fn wardrive_esp_status(on: bool) -> Event {
    let mut status = pool_status(ChannelPool::default());
    if let Event::Link(LinkEvent::Message(BridgeToHost::Status { bluetooth, .. })) = &mut status {
        bluetooth.wardrive_esp = on;
    }
    status
}

#[test]
fn engine_reports_wardrive_esp_when_status_arrives() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(connected(), clock.at(0));
    let shown = |engine: &FleetEngine| engine.snapshot(clock.at(1), StoreStats::default());

    engine.handle(wardrive_esp_status(true), clock.at(1));
    assert_eq!(shown(&engine).wardrive_esp, Some(true));

    // Another bridge after a reconnect: the latest `Status` is what the view shows.
    engine.handle(disconnected("unplugged"), clock.at(1));
    engine.handle(connected(), clock.at(1));
    engine.handle(wardrive_esp_status(false), clock.at(1));
    assert_eq!(shown(&engine).wardrive_esp, Some(false));
}

#[test]
fn engine_reports_no_wardrive_esp_when_no_status_has_arrived() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(connected(), clock.at(0));

    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());

    assert_eq!(snapshot.wardrive_esp, None, "off is the device's to say");
}

#[test]
fn engine_names_power_cycle_outcome_when_bridge_answers() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected_board(NODE, NodeBoard::Carrier6), clock.at(0));
    let b1 = Slot::new(1, 0).expect("B1");
    let a5 = Slot::new(0, 4).expect("A5");
    let cases = [
        (b1, PowerOutcome::Done, "N4 power-cycled"),
        (b1, PowerOutcome::NoCarrier, "this device has no node slots, so it cannot switch"),
        (a5, PowerOutcome::NotDriven, "A5 is not a slot on this 6-node device"),
        (b1, PowerOutcome::Failed, "N4 was not power-cycled: the device's node power switch did"),
    ];
    let mut last_id = 0;
    for (slot, outcome, want) in cases {
        let answer = Event::Link(LinkEvent::Message(BridgeToHost::PowerCycled { slot, outcome }));
        engine.handle(answer, clock.at(1));
        let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
        let said = snapshot.power_answer.expect("an answer");
        assert_eq!((said.slot, said.board, said.outcome), (slot, NodeBoard::Carrier6, outcome));
        let text = power_cycled_text(said.board, said.slot, said.outcome);
        assert!(text.starts_with(want), "{outcome:?}: {text}");
        // The view shows each answer once, telling them apart by this.
        assert!(said.id > last_id, "{outcome:?}");
        last_id = said.id;
    }
}

#[test]
fn board_text_counts_nodes_when_given_any_board() {
    let said = NodeBoard::ALL.map(board_text);
    assert_eq!(said, ["no node slots", "6-node device", "10-node device", "14-node device"]);
}

#[test]
fn power_cycled_text_names_no_part_when_given_any_board_and_outcome() {
    let outcomes = [
        PowerOutcome::Done,
        PowerOutcome::NoCarrier,
        PowerOutcome::NotDriven,
        PowerOutcome::Failed,
    ];
    let slot = Slot::new(1, 6).expect("B7");
    for board in NodeBoard::ALL {
        for outcome in outcomes {
            let text = power_cycled_text(board, slot, outcome);
            let lower = text.to_lowercase();
            for word in ["carrier", "expander", "bridge"] {
                assert!(!lower.contains(word), "{board:?} {outcome:?}: {text}");
            }
        }
    }
    assert!(!NO_CARRIER.contains("carrier"), "{NO_CARRIER}");
}

#[test]
fn engine_sends_format_sd_then_get_status_when_commanded() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(Event::Command(Command::FormatSd), clock.at(1));

    // The bridge marks the card formatting before it answers the poll, so the `Status` says so.
    assert_eq!(batch.bulk, [HostToBridge::FormatSd, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
    let later = engine.handle(Event::Tick, clock.at(30));
    assert!(!later.bulk.contains(&HostToBridge::FormatSd), "a format is sent once");
}

/// A `Status` on the default pool with every slot present, reporting `sd`.
fn sd_status(sd: Option<SdStatus>) -> Event {
    let mut status = pool_status(ChannelPool::default());
    if let Event::Link(LinkEvent::Message(BridgeToHost::Status { sd: reported, .. })) = &mut status
    {
        *reported = sd;
    }
    status
}

#[test]
fn engine_reports_sd_card_when_status_arrives() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(connected(), clock.at(0));
    let shown = |engine: &FleetEngine| {
        engine.snapshot(clock.at(1), StoreStats::default()).bridge_status.map(|status| status.sd)
    };
    assert_eq!(shown(&engine), None, "no `Status` yet");

    let card = SdStatus::card(SdState::Ready, 60_350, Some(55_000));
    engine.handle(sd_status(Some(card)), clock.at(1));
    assert_eq!(shown(&engine), Some(Some(card)));

    // A bridge with no slot.
    engine.handle(sd_status(None), clock.at(1));
    assert_eq!(shown(&engine), Some(None));
}

#[test]
fn engine_sends_set_sd_log_then_get_status_when_commanded() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(Event::Command(Command::SetSdLog(false)), clock.at(1));

    // The bridge stores the setting before it answers the poll, so the `Status` carries it.
    assert_eq!(batch.bulk, [HostToBridge::SetSdLog { on: false }, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
    // The bridge keeps the setting, so nothing re-sends it.
    let later = engine.handle(Event::Tick, clock.at(30));
    assert!(!later.bulk.iter().any(|cmd| matches!(cmd, HostToBridge::SetSdLog { .. })));
}

#[test]
fn engine_reports_sd_log_when_status_arrives() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(connected(), clock.at(0));
    let shown = |engine: &FleetEngine| engine.snapshot(clock.at(1), StoreStats::default()).sd_log;

    let on = SdLog { on: true, state: SdLogState::Waiting, ..SdLog::OFF };
    let card = SdStatus { log: on, ..SdStatus::card(SdState::NoCard, 0, None) };
    engine.handle(sd_status(Some(card)), clock.at(1));
    assert_eq!(shown(&engine), Some(true));

    engine.handle(sd_status(Some(SdStatus::card(SdState::NoCard, 0, None))), clock.at(1));
    assert_eq!(shown(&engine), Some(false));

    // A bridge with no slot has no setting to show.
    engine.handle(sd_status(None), clock.at(1));
    assert_eq!(shown(&engine), None);
}

#[test]
fn engine_reports_no_sd_log_when_no_status_has_arrived() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(connected(), clock.at(0));

    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());

    assert_eq!(snapshot.sd_log, None, "the setting is the device's to say");
}

#[test]
fn engine_sends_set_sd_speed_then_get_status_when_commanded() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(Event::Command(Command::SetSdSpeed(SdSpeed::Mhz20)), clock.at(1));

    // The bridge stores the setting before it answers the poll, so the `Status` carries it.
    let set = HostToBridge::SetSdSpeed { speed: SdSpeed::Mhz20 };
    assert_eq!(batch.bulk, [set, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
    // The bridge keeps the setting, so nothing re-sends it.
    let later = engine.handle(Event::Tick, clock.at(30));
    assert!(!later.bulk.iter().any(|cmd| matches!(cmd, HostToBridge::SetSdSpeed { .. })));
}

#[test]
fn engine_sends_open_pairing_when_commanded() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(Event::Command(Command::OpenPairing), clock.at(1));

    // The `Status` behind it shows the window open.
    assert_eq!(batch.bulk, [HostToBridge::OpenPairing, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
}

#[test]
fn engine_sends_clear_bonds_then_status_when_commanded() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(Event::Command(Command::ClearBonds), clock.at(1));

    // The `Status` behind it shows the bonds gone.
    assert_eq!(batch.bulk, [HostToBridge::ClearBonds, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
}

#[test]
fn engine_reports_sd_speed_when_status_arrives() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    engine.handle(connected(), clock.at(0));
    let shown = |engine: &FleetEngine| engine.snapshot(clock.at(1), StoreStats::default()).sd_speed;
    assert_eq!(shown(&engine), None, "the setting is the device's to say");

    let card = SdStatus { speed: SdSpeed::Mhz20, ..SdStatus::card(SdState::NoCard, 0, None) };
    engine.handle(sd_status(Some(card)), clock.at(1));
    assert_eq!(shown(&engine), Some(SdSpeed::Mhz20));

    engine.handle(sd_status(Some(SdStatus::card(SdState::NoCard, 0, None))), clock.at(1));
    assert_eq!(shown(&engine), Some(SdSpeed::Mhz8));

    // A bridge with no slot has no setting to show.
    engine.handle(sd_status(None), clock.at(1));
    assert_eq!(shown(&engine), None);
}

#[test]
fn engine_names_sd_format_outcome_and_polls_status_when_bridge_answers() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    let cases = [
        (SdFormatOutcome::Done, "SD card formatted"),
        (SdFormatOutcome::NoCard, "no SD card to format"),
        (SdFormatOutcome::Busy, "the SD card is already being formatted"),
        (SdFormatOutcome::Failed, "the SD card format failed"),
    ];
    let mut last_id = 0;
    for (outcome, want) in cases {
        let answer = Event::Link(LinkEvent::Message(BridgeToHost::SdFormatted { outcome }));
        let batch = engine.handle(answer, clock.at(1));
        // The card's new state, without waiting for the next poll.
        assert_eq!(batch.bulk, [HostToBridge::GetStatus], "{outcome:?}");
        let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
        let said = snapshot.sd_answer.expect("an answer");
        assert_eq!(said.outcome, outcome);
        assert_eq!(sd_formatted_text(said.outcome), want, "{outcome:?}");
        // The view shows each answer once, telling them apart by this.
        assert!(said.id > last_id, "{outcome:?}");
        last_id = said.id;
    }
}

// ---------------------------------------------------------------------------
// The pool: the bridge's `Status` reports what its planner cuts, and `Command::SetPool`
// asks the bridge to change it.
// ---------------------------------------------------------------------------

fn set_pool(pool: ChannelPool) -> Event {
    Event::Command(Command::SetPool { pool })
}

#[test]
fn engine_keeps_pool_when_link_drops() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Eu, EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(1));
    engine.handle(disconnected("unplugged"), clock.at(2));
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert_eq!(snapshot.pool, Some(ChannelPool::Eu));
}

#[test]
fn engine_sends_set_pool_then_status_poll_when_operator_sets_pool() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let batch = engine.handle(set_pool(ChannelPool::Us), clock.at(3));

    // The bridge takes the pool before it answers the poll, so the `Status` carries it.
    assert_eq!(
        batch.bulk,
        [HostToBridge::SetPool { pool: ChannelPool::Us }, HostToBridge::GetStatus]
    );
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
    assert_eq!(
        engine.snapshot(clock.at(3), StoreStats::default()).pool,
        Some(ChannelPool::default()),
        "the pool is the device's until its `Status` says otherwise"
    );
}

// ---------------------------------------------------------------------------
// The planner: the bridge's `Status` reports what it deals with, and `Command::SetPlanner` asks
// the bridge to change it, as the pool's do.
// ---------------------------------------------------------------------------

/// A `Status` reporting `planner`, on the default pool with every slot present.
fn planner_status(planner: PlanSettings) -> Event {
    BRIDGE_PLANNER.set(planner);
    pool_status(ChannelPool::default())
}

/// The even deal, which no bridge here reports until a test sets it.
const EVEN: PlanSettings = PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO };

/// The weighted deal with `sparse_nodes`.
fn weighted(sparse_nodes: SparseNodes) -> PlanSettings {
    PlanSettings { planner: Planner::Weighted, sparse_nodes }
}

#[test]
fn engine_sends_set_planner_then_status_poll_when_operator_sets_planner() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let asked = EVEN;
    let batch = engine.handle(Event::Command(Command::SetPlanner(asked)), clock.at(3));

    // The bridge takes the planner before it answers the poll, so the `Status` carries it.
    assert_eq!(batch.bulk, [HostToBridge::SetPlanner { planner: asked }, HostToBridge::GetStatus]);
    assert!(batch.urgent.is_empty() && batch.records.is_empty());
    assert_eq!(
        engine.snapshot(clock.at(3), StoreStats::default()).planner,
        Some(PlanSettings::DEFAULT),
        "the planner is the device's until its `Status` says otherwise"
    );
}

#[test]
fn engine_snapshot_lacks_planner_when_no_status_arrived() {
    let clock = Clock::new();
    let engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    let snapshot = engine.snapshot(clock.at(0), StoreStats::default());
    assert_eq!(snapshot.planner, None);
    assert_eq!(engine.capture_settings().planner, None);
}

#[test]
fn engine_snapshot_follows_planner_when_each_status_reports_it() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let three = weighted(SparseNodes::fixed(3).expect("three"));
    for (at, planner) in [(1, weighted(SparseNodes::AUTO)), (2, three), (3, EVEN)] {
        engine.handle(planner_status(planner), clock.at(at));
        assert_eq!(engine.snapshot(clock.at(at), StoreStats::default()).planner, Some(planner));
        assert_eq!(engine.capture_settings().planner, Some(planner));
    }
}

#[test]
fn engine_keeps_planner_when_link_drops() {
    let clock = Clock::new();
    let mut engine = FleetEngine::new(EngineConfig::default(), clock.at(0));
    let planner = weighted(SparseNodes::fixed(2).expect("two"));
    engine.handle(planner_status(planner), clock.at(0));
    engine.handle(connected(), clock.at(1));
    engine.handle(disconnected("unplugged"), clock.at(2));
    let snapshot = engine.snapshot(clock.at(2), StoreStats::default());
    assert_eq!(snapshot.planner, Some(planner));
}

thread_local! {
    /// The calling test's captured lines, while [`Logs::during`] runs.
    static CAPTURED: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// The engine's node-membership, scan start, GPS wait and GPS aiding log lines, each as
/// `field=value` pairs.
///
/// One global subscriber with a per-thread capture, not `with_default` per test: a scoped
/// subscriber coming and going while other tests run lets tracing cache a callsite as disabled.
struct Logs;

impl tracing::Subscriber for Logs {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write;
                write!(&mut self.0, "{}={value:?} ", field.name()).unwrap();
            }
        }
        if *event.metadata().level() > tracing::Level::INFO {
            return;
        }
        let mut fields = Fields(String::new());
        event.record(&mut fields);
        // Lag lines are not about membership or the GPS wait.
        if fields.0.starts_with("message=node ")
            || fields.0.starts_with("message=host needs")
            || fields.0.starts_with("message=gps searching")
            || fields.0.starts_with("message=awaiting the platform's location")
            || fields.0.starts_with("message=gps fix held")
            || fields.0.starts_with("message=gps aiding")
            || fields.0.starts_with("message=gps database")
            || fields.0.starts_with("message=device ")
            || fields.0.starts_with("message=waiting for a GPS fix")
        {
            CAPTURED.with_borrow_mut(|lines| lines.as_mut().map(|lines| lines.push(fields.0)));
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

impl Logs {
    /// Runs `f`, then returns the lines it logged on this thread.
    fn during(f: impl FnOnce()) -> Vec<String> {
        static INSTALL: std::sync::Once = std::sync::Once::new();
        INSTALL.call_once(|| tracing::subscriber::set_global_default(Logs).expect("no other"));
        // A callsite another thread registered while the sink was being installed can have
        // cached it as disabled; recompute every callsite's interest.
        tracing::callsite::rebuild_interest_cache();
        CAPTURED.set(Some(Vec::new()));
        f();
        CAPTURED.take().unwrap_or_default()
    }
}

#[test]
fn engine_logs_node_joined_when_first_heartbeat_arrives() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);

    let lines = Logs::during(|| {
        engine.handle(heartbeat(NODE, 1), clock.at(1));
    });

    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("message=node joined"), "{lines:?}");
    assert!(lines[0].contains(&format!("slot={}", slot_of(NODE))), "{lines:?}");
}

#[test]
fn engine_logs_node_left_when_heartbeats_stop_for_topology_timeout() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));

    // Eviction waits until the link has been up a whole timeout, which it has by then.
    let t = timeout_s();
    let lines = Logs::during(|| {
        engine.handle(Event::Tick, clock.at(t + 2));
        engine.handle(Event::Tick, clock.at(t + 3));
    });

    assert_eq!(lines.len(), 1, "logged once: {lines:?}");
    assert!(lines[0].contains("message=node left the fleet"), "{lines:?}");
    assert!(lines[0].contains(&format!("slot={}", slot_of(NODE))), "{lines:?}");
    assert!(lines[0].contains("reason=\"silent\""), "{lines:?}");
    assert!(lines[0].contains(&format!("silent_ms={}", (t + 1) * 1000)), "{lines:?}");
}

#[test]
fn engine_logs_node_returned_when_heartbeat_follows_departure() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(Event::Tick, clock.at(2 + timeout_s()));

    let lines = Logs::during(|| {
        engine.handle(heartbeat(NODE, 2), clock.at(421));
        engine.handle(heartbeat(NODE, 3), clock.at(422));
    });

    assert_eq!(lines.len(), 1, "logged once: {lines:?}");
    assert!(lines[0].contains("message=node returned"), "{lines:?}");
    assert!(lines[0].contains(&format!("slot={}", slot_of(NODE))), "{lines:?}");
    assert!(lines[0].contains("silent_ms=420000"), "{lines:?}");
}

#[test]
fn engine_logs_node_restarted_when_heartbeat_counter_decreases() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 175), clock.at(1));

    let lines = Logs::during(|| {
        engine.handle(heartbeat(NODE, 2), clock.at(2));
        engine.handle(heartbeat(NODE, 3), clock.at(3));
    });

    assert_eq!(lines.len(), 1, "logged once: {lines:?}");
    assert!(lines[0].contains("message=node restarted"), "{lines:?}");
    assert!(lines[0].contains(&format!("slot={}", slot_of(NODE))), "{lines:?}");
    assert!(lines[0].contains("counter_before=175 counter_after=2"), "{lines:?}");
}

#[test]
fn engine_logs_slot_label_when_node_restarts_on_a_carrier() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected_board(NODE, NodeBoard::Carrier14), clock.at(0));
    let b1 = Slot::new(1, 0).expect("B1");
    let from_b1 =
        |counter| from_slot(b1, UpType::Heartbeat.as_u8(), &beat_msg(NODE, counter).encode(), 0);
    engine.handle(from_b1(175), clock.at(1));

    let lines = Logs::during(|| {
        engine.handle(from_b1(2), clock.at(2));
    });

    assert!(lines[0].contains("message=node restarted"), "{lines:?}");
    assert!(lines[0].contains("slot=N8"), "{lines:?}");
}

#[test]
fn engine_logs_radio_off_once_when_node_first_reports_it() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));

    let lines = Logs::during(|| {
        for counter in 2..5 {
            let beat = beat_at(NODE, counter, 0, radio_off_capabilities(), 0);
            engine.handle(beat, clock.at(u64::from(counter)));
        }
    });

    assert_eq!(lines.len(), 1, "logged once: {lines:?}");
    assert!(lines[0].contains("message=node radio is off"), "{lines:?}");
    assert!(lines[0].contains(&format!("slot={}", slot_of(NODE))), "{lines:?}");
}

#[test]
fn engine_logs_slot_when_heartbeat_names_another_version() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let lines = Logs::during(|| {
        engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 0), clock.at(1));
        engine.handle(beat_at(OTHER, 1, 0, ahead_capabilities(), 0), clock.at(1));
    });

    let line = |message: &str| lines.iter().find(|line| line.contains(message)).expect(message);
    assert!(line("message=node needs update").contains(&format!("slot={}", slot_of(NODE))));
    assert!(
        line("message=host needs update to drive this node")
            .contains(&format!("slot={}", slot_of(OTHER)))
    );
}

#[test]
fn engine_logs_reset_cause_when_node_restarts() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 175), clock.at(1));

    let msg = HeartbeatMsg { reset_cause: ResetCause::Brownout, ..beat_msg(NODE, 2) };
    let lines = Logs::during(|| {
        engine.handle(beat(msg, 0), clock.at(2));
    });

    assert_eq!(lines.len(), 1, "logged once: {lines:?}");
    assert!(lines[0].contains("message=node restarted"), "{lines:?}");
    assert!(lines[0].contains("reset=brownout"), "{lines:?}");
}

/// `src`'s panic record, carrying `text`.
fn panic_from(src: Mac, text: &str) -> Event {
    let mut body = [0; PANIC_MAX];
    let len = PanicMsg { mac: src, text }.encode_into(&mut body).expect("fits");
    rx(src, UpType::Panic, &body[..len])
}

/// The node panics a batch records.
fn panics(batch: &ActionBatch) -> Vec<NodePanic> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::NodePanic(panic) => Some(panic.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn engine_records_panic_with_heartbeat_reset_cause_when_node_reports_last_boot() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(booted_beat(NODE, 1, ResetCause::Software), clock.at(1));

    let mut batch = None;
    let lines = Logs::during(|| {
        batch = Some(engine.handle(panic_from(NODE, "src/main.rs:9:5: oops"), clock.at(2)));
    });

    let want = NodePanic {
        node_mac: NODE,
        rx_at_ms: clock.at(2).unix_ms,
        slot: slot_of(NODE),
        reset_cause: Some(ResetCause::Software),
        message: "src/main.rs:9:5: oops".to_owned(),
    };
    assert_eq!(panics(&batch.expect("handled")), [want]);
    assert_eq!(lines.len(), 1, "logged once: {lines:?}");
    assert!(
        lines[0].starts_with("message=node panicked last boot: src/main.rs:9:5: oops"),
        "{lines:?}"
    );
    assert!(lines[0].contains(&format!("slot={}", slot_of(NODE))), "{lines:?}");
    assert_eq!(counters(&engine).undecodable, 0);
}

#[test]
fn engine_records_panic_without_reset_cause_when_no_heartbeat_came_first() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let batch = engine.handle(panic_from(NODE, ""), clock.at(1));

    let got = panics(&batch);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((got[0].node_mac, got[0].reset_cause), (NODE, None));
}

#[test]
fn engine_records_panic_without_reset_cause_when_slot_holds_another_mac() {
    // The slot's heartbeat said why its board booted, and the panic names another board: that
    // cause is not this panic's. A panic names no board for the slot either.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(booted_beat(NODE, 1, ResetCause::Software), clock.at(1));

    let mut body = [0; PANIC_MAX];
    let len = PanicMsg { mac: OTHER, text: "" }.encode_into(&mut body).expect("fits");
    let panic = from_slot(slot_of(NODE), UpType::Panic.as_u8(), &body[..len], 0);
    let batch = engine.handle(panic, clock.at(2));

    let got = panics(&batch);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((got[0].node_mac, got[0].slot, got[0].reset_cause), (OTHER, slot_of(NODE), None));
    assert_eq!(engine.nodes().count(), 1);
    assert_eq!(node_at(&engine, NODE).mac, Some(NODE));
}

#[test]
fn engine_counts_incompatible_when_panic_body_is_too_long() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);

    let batch = engine.handle(rx(NODE, UpType::Panic, &[b'x'; PANIC_MAX + 1]), clock.at(1));

    assert!(panics(&batch).is_empty());
    assert_eq!((counters(&engine).incompatible, counters(&engine).undecodable), (1, 0));
}

/// Two channels of listen counts, one that received nothing.
const LISTEN_CHANNELS: [ListenChannel; 2] = [
    ListenChannel {
        channel: 1,
        dwells: 8,
        frames: 900,
        beacons: 120,
        weakest_rssi: Some(-91),
        noise_floor_min: Some(-97),
        noise_floor_max: Some(-95),
    },
    ListenChannel {
        channel: 44,
        dwells: 8,
        frames: 0,
        beacons: 0,
        weakest_rssi: None,
        noise_floor_min: None,
        noise_floor_max: None,
    },
];

/// `src`'s listen record, carrying [`LISTEN_CHANNELS`].
fn listen_from(src: Mac) -> Event {
    let mut body = [0; LISTEN_MAX];
    let len = ListenMsg::encode_into(src, LISTEN_CHANNELS, &mut body).expect("fits");
    rx(src, UpType::Listen, &body[..len])
}

/// The listen records a batch carries.
fn listens(batch: &ActionBatch) -> Vec<Listen> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Listen(listen) => Some(listen.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn engine_records_listen_with_its_channels_when_node_is_drivable() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));

    let batch = engine.handle(listen_from(NODE), clock.at(2));

    let want = Listen {
        node_mac: NODE,
        rx_at_ms: clock.at(2).unix_ms,
        slot: slot_of(NODE),
        channels: LISTEN_CHANNELS.to_vec(),
    };
    assert_eq!(listens(&batch), [want]);
    assert_eq!((counters(&engine).incompatible, counters(&engine).undecodable), (0, 0));
}

#[test]
fn engine_counts_incompatible_when_listen_comes_from_another_minor() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 0), clock.at(1));

    let batch = engine.handle(listen_from(NODE), clock.at(2));

    assert!(listens(&batch).is_empty());
    assert_eq!((counters(&engine).incompatible, counters(&engine).undecodable), (1, 0));
}

#[test]
fn engine_ignores_update_status_when_node_runs_another_minor() {
    // An outdated node is the one an update goes to, so its status is no fault of its layout.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 1_000), clock.at(0));
    let before = engine.counters();

    engine.handle(from_slot(slot_of(NODE), UpType::UpdateStatus as u8, &[0], 2_000), clock.at(1));

    let after = engine.counters();
    assert_eq!(after.incompatible, before.incompatible);
    assert_eq!(after.undecodable, before.undecodable);
}

#[test]
fn engine_counts_undecodable_when_unknown_record_comes_from_another_minor() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(beat_at(NODE, 1, 0, outdated_capabilities(), 1_000), clock.at(0));
    let before = engine.counters();

    engine.handle(from_slot(slot_of(NODE), 0xEE, &[0], 2_000), clock.at(1));

    let after = engine.counters();
    assert_eq!(after.incompatible, before.incompatible);
    assert_eq!(after.undecodable, before.undecodable + 1);
}

#[test]
fn engine_counts_incompatible_when_listen_body_has_another_length() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let mut body = [0; LISTEN_MAX + 1];
    let len = ListenMsg::encode_into(NODE, LISTEN_CHANNELS, &mut body).expect("fits");

    // A byte past the last record: a build whose record is wider.
    let batch = engine.handle(rx(NODE, UpType::Listen, &body[..=len]), clock.at(1));

    assert!(listens(&batch).is_empty());
    assert_eq!((counters(&engine).incompatible, counters(&engine).undecodable), (1, 0));
}

#[test]
fn engine_counts_undecodable_when_listen_names_channel_fourteen() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    let mut body = [0; LISTEN_MAX];
    let len = ListenMsg::encode_into(NODE, LISTEN_CHANNELS, &mut body).expect("fits");
    body[7] = 14;

    let batch = engine.handle(rx(NODE, UpType::Listen, &body[..len]), clock.at(1));

    assert!(listens(&batch).is_empty());
    assert_eq!((counters(&engine).incompatible, counters(&engine).undecodable), (0, 1));
}

/// A heartbeat from a node that booted for `cause`.
fn booted_beat(src: Mac, counter: u32, cause: ResetCause) -> Event {
    beat(HeartbeatMsg { reset_cause: cause, ..beat_msg(src, counter) }, 0)
}

#[test]
fn engine_records_fault_restart_when_node_restarts_for_brownout() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 175), clock.at(1));
    engine.handle(booted_beat(NODE, 2, ResetCause::Brownout), clock.at(2));

    let node = engine.nodes().next().expect("the node");
    assert_eq!(node.fault_restart, Some(ResetCause::Brownout));
    assert_eq!(node.fault_restarts, 1);
}

#[test]
fn engine_ignores_restart_when_operator_reset_node() {
    for cause in [ResetCause::PowerOn, ResetCause::External] {
        let clock = Clock::new();
        let mut engine = engine(EngineConfig::default(), &clock);
        engine.handle(heartbeat(NODE, 175), clock.at(1));
        engine.handle(booted_beat(NODE, 2, cause), clock.at(2));

        let node = engine.nodes().next().expect("the node");
        assert_eq!(node.reboots, 1, "{cause}: still a restart");
        assert_eq!(node.fault_restart, None, "{cause}");
        assert_eq!(node.fault_restarts, 0, "{cause}");
    }
}

#[test]
fn engine_ignores_fault_cause_when_node_joins() {
    // The boot a first heartbeat names may predate the run.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(booted_beat(NODE, 175, ResetCause::Watchdog), clock.at(1));

    let node = engine.nodes().next().expect("the node");
    assert_eq!(node.fault_restart, None);
    assert_eq!(node.fault_restarts, 0);
}

#[test]
fn engine_counts_fault_restarts_when_node_restarts_for_faults_again() {
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(heartbeat(NODE, 175), clock.at(1));
    engine.handle(booted_beat(NODE, 2, ResetCause::Brownout), clock.at(2));
    engine.handle(booted_beat(NODE, 50, ResetCause::Brownout), clock.at(3));
    // A power cycle in between neither clears the fault nor counts as one.
    engine.handle(booted_beat(NODE, 3, ResetCause::PowerOn), clock.at(4));
    engine.handle(booted_beat(NODE, 50, ResetCause::Brownout), clock.at(5));
    engine.handle(booted_beat(NODE, 2, ResetCause::Watchdog), clock.at(6));

    let node = engine.nodes().next().expect("the node");
    assert_eq!(node.reboots, 3);
    assert_eq!(node.fault_restart, Some(ResetCause::Watchdog), "the latest");
    assert_eq!(node.fault_restarts, 2);
}

#[test]
fn engine_logs_nothing_when_heartbeats_arrive_on_time() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));

    let lines = Logs::during(|| {
        for (counter, at) in (2..).zip((6..=181).step_by(5)) {
            engine.handle(heartbeat(NODE, counter), clock.at(at));
            engine.handle(Event::Tick, clock.at(at));
        }
    });

    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn engine_logs_nothing_when_link_outage_holds_heartbeats_past_timeout() {
    let clock = Clock::new();
    let mut engine = engine_on(ChannelPool::Us, EngineConfig::default(), &clock);
    caught_up(&mut engine, &clock);
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(heartbeat(NODE, 2), clock.at(31));

    // The node beats on through the outage, and the bridge's backlog delivers those beats late.
    let lines = Logs::during(|| {
        engine.handle(disconnected("unplugged"), clock.at(40));
        for at in 41..=130 {
            engine.handle(Event::Tick, clock.at(at));
        }
        engine.handle(connected(), clock.at(131));
        engine.handle(heartbeat(NODE, 3), clock.at(131));
        for at in 132..=250 {
            if at % 5 == 0 {
                engine.handle(heartbeat(NODE, at / 5), clock.at(u64::from(at)));
            }
            engine.handle(Event::Tick, clock.at(u64::from(at)));
        }
    });

    assert!(lines.is_empty(), "{lines:?}");
}

/// Two satellites in view, tracked at 17 and 26 dB-Hz.
const GSV_TWO: &[u8] = b"$GPGSV,1,1,02,10,63,137,17,08,49,090,26,1*69";

/// A stopped `Status` from a bridge up `uptime_ms`.
fn stopped_up(uptime_ms: u32) -> Event {
    let mut status = scan_status(ScanMode::Stopped);
    if let Event::Link(LinkEvent::Message(BridgeToHost::Status { uptime_ms: up, .. })) = &mut status
    {
        *up = uptime_ms;
    }
    status
}

#[test]
fn engine_logs_gps_search_every_30_s_when_waiting_for_bridge_fix() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    // As the runtime sets them while the engine wants the sky.
    gps.set_sky_lists(true);
    let (mut engine, _) = bridge_fix_capture(&gps, &clock, true);
    engine.handle(stopped_up(90_000), clock.at(0));
    gps.feed(GSV_TWO, clock.at(1).unix_ms);

    let lines = Logs::during(|| {
        for ms in (0..=75_000).step_by(250) {
            tick_at(&mut engine, &clock, ms);
        }
    });

    // The first a whole interval in, once the lists have had time to fill.
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].starts_with("message=gps searching"), "{lines:?}");
    assert!(
        lines[0].contains("waited_s=30 bridge_up_s=90 in_view=2 tracked=2 used=0"),
        "{lines:?}"
    );
    assert!(lines[0].contains("best_snr=26 strong=0"), "{lines:?}");
    assert!(lines[1].contains("waited_s=60"), "{lines:?}");
}

/// A capture on a phone's chain that waits for a fix, connected to a bridge that reports itself
/// stopped and up 90 s.
fn phone_fix_capture(bridge: &Gps, feed: &FixFeed, clock: &Clock) -> FleetEngine {
    let config = EngineConfig {
        auto_start: true,
        wait_for_fix: true,
        position: phone_chain(bridge, feed),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine.handle(stopped_up(90_000), clock.at(0));
    engine
}

#[test]
fn engine_logs_location_awaited_when_waiting_with_a_feed_and_no_talking_receiver() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let mut engine = phone_fix_capture(&Gps::bridged(DEFAULT_MAX_AGE), &feed, &clock);
    engine.handle(no_gps_receiver(), clock.at(0));
    feed.lost(FeedLoss::Disabled);

    let lines = Logs::during(|| {
        for ms in (0..=75_000).step_by(250) {
            tick_at(&mut engine, &clock, ms);
        }
    });

    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].starts_with("message=awaiting the platform's location"), "{lines:?}");
    assert!(
        lines[0].contains("waited_s=30 bridge_up_s=90 loss=Some(Disabled) taken=0"),
        "{lines:?}"
    );
    assert!(lines[1].starts_with("message=awaiting the platform's location"), "{lines:?}");
    assert!(lines[1].contains("waited_s=60"), "{lines:?}");
}

#[test]
fn engine_logs_gps_search_when_waiting_with_a_feed_and_a_talking_receiver() {
    let clock = Clock::new();
    let bridge = Gps::bridged(DEFAULT_MAX_AGE);
    let mut engine = phone_fix_capture(&bridge, &FixFeed::new(DEFAULT_MAX_AGE), &clock);

    let lines = Logs::during(|| {
        for ms in (0..=45_000).step_by(250) {
            // Sky sentences each second: the receiver talks, with no fix.
            if ms % 1_000 == 0 {
                bridge.feed(GSV_TWO, clock.at_ms(ms).unix_ms);
            }
            tick_at(&mut engine, &clock, ms);
        }
    });

    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("message=gps searching"), "{lines:?}");
    assert!(lines[0].contains("waited_s=30"), "{lines:?}");
}

#[test]
fn engine_logs_no_gps_search_when_waiting_for_host_fix() {
    // The host's receiver keeps no sky the bridge's wait could explain.
    let clock = Clock::new();
    let gps = Gps::detached();
    let mut engine = fix_capture(&gps, &clock);

    let lines = Logs::during(|| {
        for s in [0, 30, 60] {
            engine.handle(Event::Tick, clock.at(s));
        }
    });
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn engine_logs_no_device_when_run_has_none() {
    // A log that named a device would send its reader looking for one.
    let clock = Clock::new();
    let gps = Gps::detached();
    let config = EngineConfig {
        auto_start: true,
        wait_for_fix: true,
        link: Some(HostLink::None),
        position: chain(vec![Tier::receiver(gps.clone())]),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    let lines = Logs::during(|| {
        fixes_ticked(&mut engine, &gps, &clock, [0, 1_000, 2_000, 3_000]);
        engine.handle(Event::Command(Command::StopScan), clock.at(4));
        tick_at(&mut engine, &clock, 5_000);
    });
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].starts_with("message=waiting for a GPS fix"), "{lines:?}");
    assert!(lines[1].starts_with("message=gps fix held"), "{lines:?}");
}

#[test]
fn engine_logs_wait_and_bridge_uptime_when_fix_held() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, _) = bridge_fix_capture(&gps, &clock, true);
    engine.handle(stopped_up(90_000), clock.at(0));
    tick_at(&mut engine, &clock, 0);

    let lines = Logs::during(|| {
        fixes_ticked(&mut engine, &gps, &clock, [40_000, 41_000, 42_000]);
    });

    // The tick at 40 s, the first in 30 s, logs a search too.
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].starts_with("message=gps searching"), "{lines:?}");
    assert!(lines[1].starts_with("message=gps fix held"), "{lines:?}");
    assert!(lines[1].contains("waited_s=42 bridge_up_s=90"), "{lines:?}");
}

#[test]
fn engine_logs_fix_held_without_old_uptime_when_bridge_reconnects_before_status() {
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let (mut engine, _) = bridge_fix_capture(&gps, &clock, true);
    engine.handle(stopped_up(90_000), clock.at(0));
    tick_at(&mut engine, &clock, 0);
    // The bridge restarts: its next `Status` has not landed when the fix holds.
    engine.handle(disconnected("reset"), clock.at(1));
    engine.handle(connected(), clock.at(2));

    let lines = Logs::during(|| {
        fixes_ticked(&mut engine, &gps, &clock, [10_000, 11_000, 12_000]);
    });

    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("message=gps fix held"), "{lines:?}");
    assert!(!lines[0].contains("bridge_up_s"), "{lines:?}");
}

/// A `Ready` from a bridge one major past this host's, whose rest the host did not read.
fn incompatible() -> Event {
    let version = Version::new(wartui_proto::link::BRIDGE_VERSION.major + 1, 0, 0);
    let core = BridgeCore {
        mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
        image: None,
        version,
        trial: wartui_proto::link::Trial::Settled,
        uptime_ms: 400,
        standing: Standing::of(version, wartui_proto::link::BRIDGE_VERSION, false),
    };
    Event::Link(LinkEvent::Incompatible { core, fresh: true })
}

#[test]
fn engine_sends_nothing_when_bridge_is_incompatible() {
    let clock = Clock::new();
    let config = EngineConfig { auto_start: true, ..EngineConfig::default() };
    let mut engine = FleetEngine::new(config, clock.at(0));
    let batch = engine.handle(incompatible(), clock.at(0));
    assert!(batch.urgent.is_empty() && batch.bulk.is_empty() && batch.records.is_empty());
    // No poll on the ticks, no start, and no command reaches the link.
    for secs in 1..30 {
        let batch = engine.handle(Event::Tick, clock.at(secs));
        assert!(batch.bulk.is_empty() && batch.urgent.is_empty(), "at {secs}s: {batch:?}");
    }
    let stopped = engine.handle(Event::Command(Command::StopScan), clock.at(30));
    assert!(stopped.bulk.is_empty() && stopped.urgent.is_empty(), "{stopped:?}");
    // An update's answer, the one other message such a bridge sends, records nothing.
    let status = BridgeToHost::Update(
        wartui_proto::link::UpdateStatusBytes::from_slice(&[5, 1, 0, 0, 0, 0, 0]).expect("fits"),
    );
    let batch = engine.handle(Event::Link(LinkEvent::Message(status)), clock.at(31));
    assert!(batch.records.is_empty() && batch.bulk.is_empty());
    assert!(!engine.bridge_connected());

    // A `Connected` restores normal service.
    let back = engine.handle(connected(), clock.at(32));
    assert!(back.bulk.contains(&HostToBridge::GetStatus), "{back:?}");
    assert!(engine.snapshot(clock.at(32), StoreStats::default()).incompatible.is_none());
}

#[test]
fn engine_drops_bridge_info_when_bridge_turns_incompatible() {
    // Over USB the CH343 holds the connection while the bridge reboots into another major.
    let clock = Clock::new();
    let mut engine = engine(EngineConfig::default(), &clock);
    engine.handle(connected(), clock.at(0));
    assert!(engine.bridge_connected());
    engine.handle(incompatible(), clock.at(1));
    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert!(snapshot.bridge.is_none(), "the dead life's announcement is gone");
    assert!(!snapshot.link_up);
    assert_eq!(snapshot.link_error, None, "no generic link fault");
    let core = snapshot.incompatible.expect("the device reached");
    assert_eq!(core.standing, Standing::Apart { older: wartui_proto::link::End::Host });
    assert!(!engine.bridge_connected());
}

#[test]
fn engine_drops_setting_command_when_bridge_is_incompatible() {
    // A setting only asks, and the engine keeps no record of it, so none is replayed. The scan
    // type is the run's, which the engine holds, and is asked for once the device answers.
    let clock = Clock::new();
    let config =
        EngineConfig { auto_start: true, start_bluetooth: true, ..EngineConfig::default() };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(incompatible(), clock.at(0));
    let pool =
        engine.handle(Event::Command(Command::SetPool { pool: ChannelPool::Us }), clock.at(1));
    let fan = FanDuty::new(60).expect("in range");
    let duty = engine.handle(Event::Command(Command::SetFanDuty { duty: fan }), clock.at(1));
    for batch in [&pool, &duty] {
        assert!(batch.urgent.is_empty() && batch.bulk.is_empty(), "{batch:?}");
    }

    let back = engine.handle(connected(), clock.at(2));
    let stopped = engine.handle(scan_status(ScanMode::Stopped), clock.at(2));
    let sent: Vec<&HostToBridge> =
        back.urgent.iter().chain(&back.bulk).chain(&stopped.urgent).chain(&stopped.bulk).collect();
    assert!(
        !sent
            .iter()
            .any(|cmd| matches!(cmd, HostToBridge::SetPool { .. } | HostToBridge::SetFan { .. })),
        "{sent:?}"
    );
    assert!(sent.contains(&&HostToBridge::StartScan { bluetooth: true }), "{sent:?}");
}

// ---------------------------------------------------------------------------
// A node deaf on a channel: judged from its `Listen` records, and asked once to
// calibrate its receiver again.
// ---------------------------------------------------------------------------

/// One channel's counts in a `Listen`.
fn heard(channel: u8, dwells: u16, frames: u32, weakest: i8) -> ListenChannel {
    ListenChannel {
        channel,
        dwells,
        frames,
        beacons: 0,
        weakest_rssi: Some(weakest),
        noise_floor_min: Some(-97),
        noise_floor_max: Some(-92),
    }
}

/// `src`'s `Listen` carrying `channels`.
fn listening(src: Mac, channels: &[ListenChannel]) -> Event {
    let mut body = [0; LISTEN_MAX];
    let len = ListenMsg::encode_into(src, channels.iter().copied(), &mut body).expect("fits");
    rx(src, UpType::Listen, &body[..len])
}

/// Give `feed` a fix `north_m` meters north of 0, 0, a place nobody drives, good to 5 m.
///
/// It is dated an hour past [`EPOCH_MS`], and pushed as of then, so it is ahead of the test's
/// clock throughout. The chain reads a negative age as fresh, so one fix places the device until
/// the next, and a test need not push one a second.
///
/// The feed's loss follows, which ends its fix run and leaves the fix placing the device: a run that
/// waits for a fix keeps waiting, however many ticks place it.
fn place(feed: &FixFeed, north_m: f64) {
    let at_ms = EPOCH_MS + 3_600_000;
    let fix = LocationFix {
        lat: north_m / 111_195.0,
        lon: 0.0,
        alt_msl: None,
        accuracy_m: Some(5.0),
        at_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix, at_ms), Pushed::Taken);
    feed.lost(FeedLoss::Unavailable);
}

/// A capture's engine under `config`, on a bridge that says `hello`, its scan running and its
/// device placed by `position` twice, 5 s before the test's clock starts and at 1 s, with [`NODE`]
/// heartbeating. Two, since a move is judged from no fewer. The node joined [`BOOT_QUIET`] before
/// the clock starts, so the bridge's calibration of it holds back no request.
fn scanning_at(
    position: PositionChain,
    hello: Event,
    config: EngineConfig,
    clock: &Clock,
) -> FleetEngine {
    let start = clock.at(0);
    let before = |secs: u64| Now {
        mono: start.mono.checked_sub(Duration::from_secs(secs)).expect("up a while"),
        unix_ms: start.unix_ms - i64::try_from(secs * 1_000).expect("a few seconds"),
    };
    let joined = before(BOOT_QUIET.as_secs());
    let mut engine = FleetEngine::new(EngineConfig { position, ..config }, joined);
    engine.handle(hello, joined);
    engine.handle(scan_status(ScanMode::Stopped), joined);
    engine.handle(heartbeat(NODE, 1), joined);
    engine.handle(heartbeat(NODE, 1), before(5));
    engine.handle(Event::Tick, before(5));
    engine.handle(heartbeat(NODE, 1), clock.at(1));
    engine.handle(Event::Tick, clock.at(1));
    engine
}

/// [`scanning_at`] on a moving device: 100 m on from where the ticks placed it, so every
/// `Listen` in the next 50 s counts toward a verdict.
fn moving_on(hello: Event, config: EngineConfig, clock: &Clock) -> FleetEngine {
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    place(&feed, 0.0);
    let engine = scanning_at(chain(vec![Tier::fixes(feed.clone())]), hello, config, clock);
    place(&feed, 100.0);
    engine
}

/// A capture's engine under `config`, its scan running on a moving 14-node carrier, with [`NODE`]
/// heartbeating.
fn scanning_with(config: EngineConfig, clock: &Clock) -> FleetEngine {
    moving_on(connected_board(OTHER, NodeBoard::Carrier14), config, clock)
}

/// A capture that asks deaf nodes to calibrate again, its scan running, on a moving device.
fn recovering(clock: &Clock) -> FleetEngine {
    let config = EngineConfig { auto_start: true, recover_deaf: true, ..EngineConfig::default() };
    scanning_with(config, clock)
}

/// [`recovering`], on a device placed by `position`, which the test moves.
fn recovering_at(position: PositionChain, clock: &Clock) -> FleetEngine {
    let config = EngineConfig { auto_start: true, recover_deaf: true, ..EngineConfig::default() };
    scanning_at(position, connected_board(OTHER, NodeBoard::Carrier14), config, clock)
}

/// Assert that `batch` holds no deaf pair and no request, and that `engine` has judged none of
/// `channels`.
fn assert_unjudged(engine: &FleetEngine, batch: &ActionBatch, channels: &[u8]) {
    assert!(asks(batch).is_empty() && deaf_pairs(batch).is_empty(), "{batch:?}");
    for &channel in channels {
        let pair = node_at(engine, NODE).deaf.pair(channel).expect("in the table");
        assert_eq!((pair.dwells, pair.frames, pair.verdict), (0, 0, None), "{channel}");
    }
}

/// Strong frames past both tiers: channel 48 the first, 36 the quiet one.
const STRONG: [(u8, u16, u32, i8); 2] = [(48, 1_000, 50, -80), (36, 2_000, 5, -80)];

/// [`STRONG`] as a `Listen` from [`NODE`].
fn strong() -> Event {
    listening(
        NODE,
        &STRONG.map(|(channel, dwells, frames, rssi)| heard(channel, dwells, frames, rssi)),
    )
}

#[test]
fn engine_leaves_pairs_unjudged_when_device_is_parked() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    place(&feed, 0.0);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone())]), &clock);
    // Under 50 m of wander.
    place(&feed, 30.0);

    let batch = engine.handle(strong(), clock.at(2));

    assert_unjudged(&engine, &batch, &[36, 48]);
    assert!(node_at(&engine, NODE).deaf_channels().is_empty());
    assert_eq!(listens(&batch).len(), 1, "the record is stored as ever");
}

#[test]
fn engine_leaves_pairs_unjudged_when_parked_device_has_one_stray_fix() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    place(&feed, 0.0);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone())]), &clock);
    // A tick keeps the stray, and the next fix is back where the device is parked.
    place(&feed, 500.0);
    engine.handle(Event::Tick, clock.at(6));
    place(&feed, 0.0);

    for secs in [7, 30, 60] {
        let batch = engine.handle(strong(), clock.at(secs));
        assert_unjudged(&engine, &batch, &[36, 48]);
    }
}

#[test]
fn engine_flags_deaf_pairs_when_device_is_moving() {
    // The same counts as the parked device's.
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    place(&feed, 0.0);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone())]), &clock);
    place(&feed, 60.0);

    let batch = engine.handle(strong(), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [36, 48]);
    assert_eq!(asks(&batch), [slot_of(NODE)]);
    let tiers: Vec<_> = deaf_pairs(&batch).iter().map(|pair| (pair.channel, pair.tier)).collect();
    assert_eq!(tiers, [(48, DeafTier::Frames), (36, DeafTier::FewFrames)]);
}

#[test]
fn engine_judges_pair_healthy_when_weak_frame_was_heard_while_parked() {
    // A weak frame shows the node hears, moving or not.
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    place(&feed, 0.0);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone())]), &clock);
    engine.handle(listening(NODE, &[heard(48, 1_000, 50, -90)]), clock.at(2));
    let parked = *node_at(&engine, NODE).deaf.pair(48).expect("in the table");
    assert_eq!((parked.dwells, parked.weakest_rssi, parked.verdict), (0, Some(-90), None));
    place(&feed, 100.0);

    let batch = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(7));

    let pair = *node_at(&engine, NODE).deaf.pair(48).expect("in the table");
    assert_eq!((pair.dwells, pair.frames), (1_000, 50), "the moving record's alone");
    assert_eq!((pair.weakest_rssi, pair.verdict), (Some(-90), Some(Verdict::Healthy)));
    assert!(asks(&batch).is_empty() && deaf_pairs(&batch).is_empty());
}

#[test]
fn engine_leaves_pairs_unjudged_when_there_is_no_fix() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed)]), &clock);

    let batch = engine.handle(strong(), clock.at(2));

    assert_unjudged(&engine, &batch, &[36, 48]);
}

#[test]
fn engine_leaves_pairs_unjudged_when_position_is_static() {
    let clock = Clock::new();
    let mut engine = recovering_at(chain(vec![Tier::fixed(0.0, 0.0, None)]), &clock);

    let batch = engine.handle(strong(), clock.at(2));

    assert_unjudged(&engine, &batch, &[36, 48]);
}

#[test]
fn engine_leaves_pairs_unjudged_when_position_falls_back_to_static() {
    // The typed-in position is a kilometer from the last fix, and the device has not moved there.
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let far = Tier::fixed(1_000.0 / 111_195.0, 0.0, None);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone()), far]), &clock);
    // Two positions kept, the last held for its 5 s and then aged out.
    for secs in [2, 7] {
        let at_ms = clock.at(secs).unix_ms;
        let here = LocationFix { lat: 0.0, lon: 0.0, ..phone_fix(at_ms) };
        assert_eq!(feed.push(here, at_ms), Pushed::Taken);
        engine.handle(Event::Tick, clock.at(secs));
    }

    let batch = engine.handle(strong(), clock.at(15));

    assert_unjudged(&engine, &batch, &[36, 48]);
}

#[test]
fn engine_judges_movement_the_same_when_host_clock_steps() {
    // Between the tick that placed the device and the records. Movement is timed by the monotonic
    // clock, so a parked device stays parked and a moving one keeps moving, whichever way the step
    // goes. Forward, it stays short of the hour `place` dates its fixes ahead.
    let parked: (f64, &[u8]) = (30.0, &[]);
    let moving: (f64, &[u8]) = (100.0, &[36, 48]);
    for ((north_m, deaf), step_ms) in
        [(parked, -3_600_000), (moving, -3_600_000), (parked, 1_800_000), (moving, 1_800_000)]
    {
        let clock = Clock::new();
        let feed = FixFeed::new(DEFAULT_MAX_AGE);
        place(&feed, 0.0);
        let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone())]), &clock);
        let stepped = |secs| {
            let now = clock.at(secs);
            Now { unix_ms: now.unix_ms + step_ms, ..now }
        };
        engine.handle(Event::Tick, stepped(6));
        place(&feed, north_m);

        engine.handle(strong(), stepped(7));

        assert_eq!(node_at(&engine, NODE).deaf_channels(), deaf, "{north_m} m, {step_ms} ms");
    }
}

#[test]
fn engine_leaves_pairs_unjudged_when_movement_is_over_a_minute_old() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    place(&feed, 0.0);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone())]), &clock);
    place(&feed, 100.0);

    // Asked with no tick since the one at 1 s last placed the device.
    let batch = engine.handle(strong(), clock.at(62));

    assert_unjudged(&engine, &batch, &[36, 48]);
}

/// The nodes a batch asks to calibrate again. A deaf node never gets anything else.
fn asks(batch: &ActionBatch) -> Vec<Slot> {
    asks_by_id(batch).into_iter().map(|(slot, _)| slot).collect()
}

/// [`asks`], each with its send id.
fn asks_by_id(batch: &ActionBatch) -> Vec<(Slot, u16)> {
    batch
        .bulk
        .iter()
        .chain(&batch.urgent)
        .filter_map(|cmd| match cmd {
            HostToBridge::ToNode { slot, id, kind, body } => {
                assert_eq!((*kind, body.as_slice()), (DownType::Recalibrate.as_u8(), &[][..]));
                Some((*slot, *id))
            }
            HostToBridge::PowerCycle { slot } => panic!("{slot:?} power-cycled by the engine"),
            _ => None,
        })
        .collect()
}

/// The deaf pairs a batch records.
fn deaf_pairs(batch: &ActionBatch) -> Vec<DeafPair> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::DeafPair(pair) => Some(*pair),
            _ => None,
        })
        .collect()
}

/// The power-cycle answers a batch records.
fn cycle_answers(batch: &ActionBatch) -> Vec<PowerCycled> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::PowerCycle(cycled) => Some(*cycled),
            _ => None,
        })
        .collect()
}

/// What a batch records of requests to calibrate.
fn calibrations(batch: &ActionBatch) -> Vec<Calibration> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Calibration(row) => Some(*row),
            _ => None,
        })
        .collect()
}

/// A `calibration` row of [`NODE`]'s at `at_ms`, which took `took_ms`.
fn calibration(at_ms: i64, outcome: CalibrationOutcome, took_ms: Option<u16>) -> Calibration {
    Calibration { rx_at_ms: at_ms, slot: slot_of(NODE), node_mac: NODE, outcome, took_ms }
}

/// `src`'s answer to a request to calibrate, taking 45 ms if it attempted one.
fn recalibrated(src: Mac, result: Recalibration) -> Event {
    let took_ms = if result.attempted() { 45 } else { 0 };
    rx(src, UpType::Recalibrated, &Recalibrated { mac: src, result, took_ms }.encode())
}

/// The bridge's word that it could not deliver the record sent as `id`.
fn undelivered(id: u16) -> Event {
    let reason = Undelivered::Timeout;
    Event::Link(LinkEvent::Message(BridgeToHost::Undelivered { id, reason }))
}

/// `src`'s `Listen` of a pair past the guard, deaf on `channel`.
fn deaf_on(src: Mac, channel: u8) -> Event {
    listening(src, &[heard(channel, 1_000, 50, -80)])
}

/// Where [`NODE`] stands on its one calibration.
fn deaf_try(engine: &FleetEngine) -> DeafTry {
    node_at(engine, NODE).deaf_try
}

/// [`recovering`] with [`NODE`] found deaf on 48 and asked at 2 s, and the id of the request.
fn asked(clock: &Clock) -> (FleetEngine, u16) {
    let mut engine = recovering(clock);
    let batch = engine.handle(deaf_on(NODE, 48), clock.at(2));
    let [(slot, id)] = asks_by_id(&batch)[..] else { panic!("one request: {batch:?}") };
    assert_eq!(slot, slot_of(NODE));
    assert_eq!(deaf_try(&engine), DeafTry::Asked { id, at: clock.at(2).mono });
    (engine, id)
}

/// The bridge's answer to a power-cycle of `slot`.
fn power_cycled(slot: Slot, outcome: PowerOutcome) -> Event {
    Event::Link(LinkEvent::Message(BridgeToHost::PowerCycled { slot, outcome }))
}

#[test]
fn engine_flags_deaf_pair_when_5ghz_weakest_frame_is_at_the_floor() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -85)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48]);
    assert_eq!(asks(&batch), [slot_of(NODE)]);
}

#[test]
fn engine_flags_deaf_pair_when_2ghz_weakest_frame_is_at_the_floor() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(6, 1_000, 50, -91)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [6]);
    assert_eq!(asks(&batch), [slot_of(NODE)]);
}

#[test]
fn engine_judges_pair_healthy_when_weakest_frame_is_below_the_floor() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(
        listening(NODE, &[heard(6, 1_000, 50, -92), heard(48, 1_000, 50, -86)]),
        clock.at(2),
    );

    let node = node_at(&engine, NODE);
    assert!(node.deaf_channels().is_empty());
    for channel in [6, 48] {
        let pair = node.deaf.pair(channel).expect("in the table");
        assert_eq!(pair.verdict, Some(Verdict::Healthy), "{channel}");
    }
    assert!(asks(&batch).is_empty() && deaf_pairs(&batch).is_empty());
}

#[test]
fn engine_leaves_pair_unjudged_when_dwells_are_one_short() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 999, 500, -80)]), clock.at(2));

    let node = node_at(&engine, NODE);
    assert_eq!(node.deaf.pair(48).expect("in the table").verdict, None);
    assert!(asks(&batch).is_empty());
}

#[test]
fn engine_leaves_pair_unjudged_when_frames_are_one_short() {
    // One frame short of the first tier, and one dwell short of the quiet tier.
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 1_999, 49, -80)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf.pair(48).expect("in the table").verdict, None);
    assert!(asks(&batch).is_empty());
}

#[test]
fn engine_flags_deaf_pair_when_quiet_pair_reaches_second_tier() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 2_000, 5, -85)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48]);
    assert_eq!(asks(&batch), [slot_of(NODE)]);
    let want = DeafPair {
        rx_at_ms: clock.at(2).unix_ms,
        slot: slot_of(NODE),
        node_mac: NODE,
        channel: 48,
        dwells: DEAF_QUIET_DWELLS,
        frames: DEAF_QUIET_FRAMES,
        weakest_rssi: Some(-85),
        tier: DeafTier::FewFrames,
        action: DeafAction::Calibrate,
    };
    assert_eq!(deaf_pairs(&batch), [want]);
}

#[test]
fn engine_flags_deaf_pair_when_quiet_2ghz_pair_reaches_second_tier_at_the_floor() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(6, 2_000, 5, -91)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [6]);
    assert_eq!(asks(&batch), [slot_of(NODE)]);
    let tiers: Vec<DeafTier> = deaf_pairs(&batch).iter().map(|pair| pair.tier).collect();
    assert_eq!(tiers, [DeafTier::FewFrames]);
}

#[test]
fn engine_leaves_quiet_pair_unjudged_when_frames_are_one_short_of_second_tier() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 5_000, 4, -80)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf.pair(48).expect("in the table").verdict, None);
    assert!(asks(&batch).is_empty() && deaf_pairs(&batch).is_empty());
}

#[test]
fn engine_judges_quiet_pair_healthy_when_weakest_frame_is_below_the_floor() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine
        .handle(listening(NODE, &[heard(6, 2_000, 5, -92), heard(48, 2_000, 5, -86)]), clock.at(2));

    let node = node_at(&engine, NODE);
    assert!(node.deaf_channels().is_empty());
    for channel in [6, 48] {
        let pair = node.deaf.pair(channel).expect("in the table");
        assert_eq!(pair.verdict, Some(Verdict::Healthy), "{channel}");
    }
    assert!(asks(&batch).is_empty() && deaf_pairs(&batch).is_empty());
}

#[test]
fn engine_leaves_silent_pair_unjudged_when_busy_channel_hears_no_frame() {
    // A healthy busy channel can go thousands of dwells with no frame while the car moves, and no
    // deaf pair has been seen to hear nothing, so silence is never a verdict.
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    let silent = ListenChannel { frames: 0, weakest_rssi: None, ..heard(36, 10_000, 0, 0) };

    let batch = engine.handle(listening(NODE, &[silent]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf.pair(36).expect("in the table").verdict, None);
    assert!(asks(&batch).is_empty() && deaf_pairs(&batch).is_empty());
}

#[test]
fn engine_flags_deaf_pair_when_quiet_listens_add_up_to_the_second_tier() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let first = engine.handle(listening(NODE, &[heard(48, 800, 2, -70)]), clock.at(2));
    let second = engine.handle(listening(NODE, &[heard(48, 700, 1, -75)]), clock.at(7));
    let third = engine.handle(listening(NODE, &[heard(48, 500, 2, -80)]), clock.at(12));

    assert!(asks(&first).is_empty() && asks(&second).is_empty());
    assert_eq!(asks(&third), [slot_of(NODE)]);
    let pair = deaf_pairs(&third);
    assert_eq!(pair.len(), 1);
    assert_eq!(
        (pair[0].dwells, pair[0].frames, pair[0].weakest_rssi, pair[0].tier),
        (2_000, 5, Some(-80), DeafTier::FewFrames)
    );
}

#[test]
fn engine_records_first_tier_when_pair_reaches_50_frames_past_second_tiers_dwells() {
    // Both tiers hold at once, and the first names the verdict.
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 2_500, 60, -80)]), clock.at(2));

    let tiers: Vec<DeafTier> = deaf_pairs(&batch).iter().map(|pair| pair.tier).collect();
    assert_eq!(tiers, [DeafTier::Frames]);
    assert_eq!(asks(&batch), [slot_of(NODE)]);
}

#[test]
fn engine_leaves_quiet_channel_unjudged_when_it_hears_few_frames() {
    // Channel 120 can go thousands of dwells on a handful of strong frames, and one with no frame
    // has no weakest at all. Neither is a deaf node.
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    let silent = ListenChannel { frames: 0, weakest_rssi: None, ..heard(144, 3_000, 0, 0) };

    let batch = engine.handle(listening(NODE, &[heard(120, 3_000, 4, -80), silent]), clock.at(2));

    let node = node_at(&engine, NODE);
    for channel in [120, 144] {
        assert_eq!(node.deaf.pair(channel).expect("in the table").verdict, None, "{channel}");
    }
    assert!(asks(&batch).is_empty() && deaf_pairs(&batch).is_empty());
}

#[test]
fn engine_flags_deaf_pair_when_listens_add_up_to_the_guard() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let first = engine.handle(listening(NODE, &[heard(48, 600, 30, -70)]), clock.at(2));
    let second = engine.handle(listening(NODE, &[heard(48, 400, 20, -80)]), clock.at(7));

    assert!(asks(&first).is_empty());
    assert_eq!(asks(&second), [slot_of(NODE)]);
    let pair = deaf_pairs(&second);
    assert_eq!(pair.len(), 1);
    assert_eq!(
        (pair[0].dwells, pair[0].frames, pair[0].weakest_rssi, pair[0].tier),
        (1_000, 50, Some(-80), DeafTier::Frames)
    );
}

#[test]
fn engine_keeps_deaf_verdict_when_a_weaker_frame_arrives_later() {
    // A pair settled deaf stays so for the node's life: a calibration or a restart clears it.
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(2));

    engine.handle(listening(NODE, &[heard(48, 10, 5, -95)]), clock.at(7));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48]);
}

/// [`recovering`] with [`NODE`] healthy on 48 in its first window, at 2 s, and then deaf there in
/// one, at 7 s.
fn deaf_once_after_healthy(clock: &Clock) -> FleetEngine {
    let mut engine = recovering(clock);
    let healthy = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -95)]), clock.at(2));
    let first = engine.handle(deaf_on(NODE, 48), clock.at(7));
    for batch in [healthy, first] {
        assert!(asks(&batch).is_empty() && deaf_pairs(&batch).is_empty(), "{batch:?}");
    }
    assert_eq!(deaf_try(&engine), DeafTry::None);
    engine
}

#[test]
fn engine_asks_for_one_calibration_when_node_goes_deaf_mid_run() {
    let clock = Clock::new();
    let mut engine = deaf_once_after_healthy(&clock);

    let second = engine.handle(listening(NODE, &[heard(48, 1_200, 75, -82)]), clock.at(12));

    assert_eq!(asks(&second), [slot_of(NODE)]);
    let want = DeafPair {
        rx_at_ms: clock.at(12).unix_ms,
        slot: slot_of(NODE),
        node_mac: NODE,
        channel: 48,
        dwells: 1_200,
        frames: 75,
        weakest_rssi: Some(-82),
        tier: DeafTier::Frames,
        action: DeafAction::Calibrate,
    };
    assert_eq!(deaf_pairs(&second), [want], "the settling window's counts");
    let later = engine.handle(deaf_on(NODE, 48), clock.at(17));
    assert!(asks(&later).is_empty() && deaf_pairs(&later).is_empty(), "settled once");
}

#[test]
fn engine_settles_first_window_after_calibrating_when_node_had_been_healthy() {
    // The calibration forgets that the pair was once healthy, so one deaf window is enough, and the
    // node's one try is used.
    let clock = Clock::new();
    let mut engine = deaf_once_after_healthy(&clock);
    engine.handle(deaf_on(NODE, 48), clock.at(12));
    engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(13));
    assert!(node_at(&engine, NODE).deaf_channels().is_empty());

    let again = engine.handle(deaf_on(NODE, 48), clock.at(17));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48]);
    let actions: Vec<_> = deaf_pairs(&again).iter().map(|pair| pair.action).collect();
    assert_eq!(actions, [DeafAction::None]);
    assert!(asks(&again).is_empty(), "one calibration a run");
}

#[test]
fn engine_asks_no_second_time_when_calibrated_node_goes_deaf_mid_run() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);
    engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(3));
    engine.handle(listening(NODE, &[heard(48, 1_000, 50, -95)]), clock.at(7));
    engine.handle(deaf_on(NODE, 48), clock.at(12));

    let again = engine.handle(deaf_on(NODE, 48), clock.at(17));
    let tick = engine.handle(Event::Tick, clock.at(30));

    let actions: Vec<_> = deaf_pairs(&again).iter().map(|pair| pair.action).collect();
    assert_eq!(actions, [DeafAction::None]);
    assert!(asks(&again).is_empty() && asks(&tick).is_empty());
    assert_eq!(deaf_try(&engine), DeafTry::Done);
}

#[test]
fn engine_settles_nothing_when_device_parks_between_two_deaf_windows() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    place(&feed, 0.0);
    let mut engine = recovering_at(chain(vec![Tier::fixes(feed.clone())]), &clock);
    place(&feed, 100.0);
    engine.handle(listening(NODE, &[heard(48, 1_000, 50, -95)]), clock.at(2));
    engine.handle(deaf_on(NODE, 48), clock.at(3));

    // Back among the positions of the last minute.
    place(&feed, 0.0);
    for secs in [4, 9, 14] {
        let parked = engine.handle(deaf_on(NODE, 48), clock.at(secs));
        assert!(asks(&parked).is_empty() && deaf_pairs(&parked).is_empty(), "{parked:?}");
    }
    place(&feed, 100.0);
    let moving = engine.handle(deaf_on(NODE, 48), clock.at(15));

    assert_eq!(asks(&moving), [slot_of(NODE)]);
    let counts: Vec<_> =
        deaf_pairs(&moving).iter().map(|pair| (pair.dwells, pair.frames)).collect();
    assert_eq!(counts, [(1_000, 50)], "the moving record's alone");
}

#[test]
fn engine_asks_for_one_calibration_when_two_channels_turn_deaf() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(
        listening(NODE, &[heard(36, 1_000, 60, -84), heard(48, 1_000, 60, -70)]),
        clock.at(2),
    );

    assert_eq!(asks(&batch), [slot_of(NODE)]);
    let pairs = deaf_pairs(&batch);
    assert_eq!(pairs.iter().map(|pair| pair.channel).collect::<Vec<_>>(), [36, 48]);
    assert!(pairs.iter().all(|pair| pair.action == DeafAction::Calibrate), "{pairs:?}");
    let node = node_at(&engine, NODE);
    assert_eq!(
        (matches!(node.deaf_try, DeafTry::Asked { .. }), node.deaf_tried_on.as_slice()),
        (true, &[36, 48][..])
    );
}

#[test]
fn engine_asks_for_calibration_in_the_listen_batch_when_nothing_holds_it() {
    // The node's heartbeat and its `Listen` arrive together. The ask rides the `Listen`'s batch,
    // ordered behind the heartbeat as an operator's command would be.
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let beat = engine.handle(heartbeat(NODE, 2), clock.at(6));
    let listen = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(6));

    assert!(asks(&beat).is_empty());
    let [(slot, id)] = asks_by_id(&listen)[..] else { panic!("one request: {listen:?}") };
    assert_eq!(slot, slot_of(NODE));
    // Never 0, and below the bridge's own ids, whose outcomes go to its planner.
    assert!((1..BRIDGE_ID).contains(&id), "{id}");
    assert_eq!(listen.bulk.len(), 1, "{listen:?}");
    assert_eq!(listens(&listen).len(), 1, "the record is stored as ever");
}

#[test]
fn engine_asks_for_no_calibration_when_recovery_is_off() {
    let clock = Clock::new();
    let config = EngineConfig { auto_start: true, ..EngineConfig::default() };
    let mut engine = scanning_with(config, &clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(2));

    assert!(asks(&batch).is_empty());
    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48], "still judged, for the view");
    let pairs = deaf_pairs(&batch);
    assert_eq!(pairs.iter().map(|pair| pair.action).collect::<Vec<_>>(), [DeafAction::None]);
}

#[test]
fn engine_asks_for_no_calibration_when_it_drives_no_capture() {
    // A watch starts no scan, so it never asks a node, whatever its configuration says.
    let clock = Clock::new();
    let config = EngineConfig { recover_deaf: true, ..EngineConfig::default() };
    let mut engine = scanning_with(config, &clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48], "judged all the same");
    assert!(asks(&batch).is_empty());
    assert!(!EngineConfig::default().recover_deaf, "off unless a capture turns it on");
}

#[test]
fn engine_asks_for_no_calibration_when_scan_has_not_started() {
    let clock = Clock::new();
    let config = EngineConfig {
        auto_start: true,
        recover_deaf: true,
        wait_for_fix: true,
        ..EngineConfig::default()
    };
    let mut engine = scanning_with(config, &clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(2));

    // The device is placed, but its feed holds no fix run, so the start waits.
    assert!(awaiting_fix(&engine, &clock));
    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48], "judged, so the scan is why");
    assert!(asks(&batch).is_empty());
}

#[test]
fn engine_asks_for_no_calibration_when_link_is_down() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(disconnected("unplugged"), clock.at(2));

    let batch = engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(2));

    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48], "judged all the same");
    assert!(asks(&batch).is_empty());
}

#[test]
fn engine_asks_for_calibration_when_device_has_no_carrier() {
    // The request goes over the node bus, so no power switch is involved.
    let clock = Clock::new();
    let config = EngineConfig { auto_start: true, recover_deaf: true, ..EngineConfig::default() };
    let mut engine = moving_on(connected(), config, &clock);

    let batch = engine.handle(deaf_on(NODE, 48), clock.at(2));

    assert_eq!(asks(&batch), [slot_of(NODE)]);
}

#[test]
fn engine_asks_for_calibration_on_a_later_listen_when_the_scan_starts_after_the_verdict() {
    // A verdict reached before the run's scan starts still asks, once the scan runs.
    let clock = Clock::new();
    let config = EngineConfig {
        auto_start: true,
        recover_deaf: true,
        wait_for_fix: true,
        ..EngineConfig::default()
    };
    let mut engine = scanning_with(config, &clock);
    engine.handle(listening(NODE, &[heard(48, 1_000, 50, -80)]), clock.at(2));
    engine.handle(Event::Command(Command::StartWithoutFix), clock.at(3));

    let batch = engine.handle(listening(NODE, &[heard(48, 10, 5, -80)]), clock.at(7));

    assert_eq!(asks(&batch), [slot_of(NODE)]);
    assert!(deaf_pairs(&batch).is_empty(), "the pair was recorded when it was judged");
}

#[test]
fn engine_clears_tally_when_node_restarts() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(heartbeat(NODE, 40), clock.at(2));
    engine.handle(listening(NODE, &[heard(48, 600, 30, -80)]), clock.at(2));

    // The counter falls: a restart, and a new life with nothing heard yet.
    engine.handle(heartbeat(NODE, 1), clock.at(7));
    let batch = engine.handle(listening(NODE, &[heard(48, 600, 30, -80)]), clock.at(7));

    let pair = *node_at(&engine, NODE).deaf.pair(48).expect("in the table");
    assert_eq!((pair.dwells, pair.verdict), (600, None));
    assert!(asks(&batch).is_empty());
}

#[test]
fn engine_clears_tally_when_another_board_takes_the_slot() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(listening(NODE, &[heard(48, 600, 30, -80)]), clock.at(2));

    // Another board in the same slot, after a carrier power cycle.
    let slot = slot_of(NODE);
    let other = beat_msg(THIRD, 1);
    engine.handle(from_slot(slot, UpType::Heartbeat.as_u8(), &other.encode(), 0), clock.at(7));
    let mut body = [0; LISTEN_MAX];
    let len = ListenMsg::encode_into(THIRD, [heard(48, 600, 30, -80)], &mut body).expect("fits");
    engine.handle(from_slot(slot, UpType::Listen.as_u8(), &body[..len], 0), clock.at(7));

    let node = engine.nodes().find(|node| node.slot == slot).expect("the slot");
    assert_eq!(node.mac, Some(THIRD));
    assert_eq!(node.deaf.pair(48).expect("in the table").dwells, 600);
}

#[test]
fn engine_ignores_listen_when_it_names_another_board_than_the_slots() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    let mut body = [0; LISTEN_MAX];
    let len = ListenMsg::encode_into(THIRD, [heard(48, 1_000, 50, -80)], &mut body).expect("fits");

    let batch = engine
        .handle(from_slot(slot_of(NODE), UpType::Listen.as_u8(), &body[..len], 0), clock.at(2));

    assert!(node_at(&engine, NODE).deaf_channels().is_empty());
    assert!(asks(&batch).is_empty());
    assert_eq!(listens(&batch).len(), 1, "stored all the same");
}

#[test]
fn engine_judges_node_afresh_when_it_calibrated() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);

    let answer = engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(3));

    let node = node_at(&engine, NODE);
    assert_eq!((node.deaf_try, node.deaf_tried_on.as_slice()), (DeafTry::Done, &[48][..]));
    let pair = node.deaf.pair(48).expect("in the table");
    assert_eq!((pair.dwells, pair.weakest_rssi, pair.verdict), (0, None, None));
    let want = calibration(clock.at(3).unix_ms, CalibrationOutcome::Calibrated, Some(45));
    assert_eq!(calibrations(&answer), [want]);

    engine.handle(listening(NODE, &[heard(48, 1_000, 50, -95)]), clock.at(7));
    let pair = *node_at(&engine, NODE).deaf.pair(48).expect("in the table");
    assert_eq!(pair.verdict, Some(Verdict::Healthy));
}

#[test]
fn engine_asks_no_second_time_when_node_is_deaf_again_after_calibrating() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);
    engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(3));

    let again = engine.handle(deaf_on(NODE, 48), clock.at(10));
    let tick = engine.handle(Event::Tick, clock.at(30));

    assert!(asks(&again).is_empty() && asks(&tick).is_empty());
    let pairs = deaf_pairs(&again);
    assert_eq!(pairs.iter().map(|pair| pair.action).collect::<Vec<_>>(), [DeafAction::None]);
    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48]);
    assert_eq!(deaf_try(&engine), DeafTry::Done);
}

#[test]
fn engine_counts_refusal_as_the_nodes_one_try_when_node_does_not_calibrate() {
    for (result, outcome, took_ms) in [
        (Recalibration::NotCalibrated, CalibrationOutcome::NotCalibrated, Some(45)),
        (Recalibration::RadioOff, CalibrationOutcome::RadioOff, None),
        (Recalibration::Updating, CalibrationOutcome::Updating, None),
    ] {
        let clock = Clock::new();
        let (mut engine, _) = asked(&clock);

        let answer = engine.handle(recalibrated(NODE, result), clock.at(3));
        let later = engine.handle(deaf_on(NODE, 36), clock.at(7));

        assert_eq!(calibrations(&answer), [calibration(clock.at(3).unix_ms, outcome, took_ms)]);
        assert_eq!(deaf_try(&engine), DeafTry::Failed, "{result:?}");
        assert_eq!(node_at(&engine, NODE).deaf_channels(), [36, 48], "nothing calibrated");
        assert!(asks(&later).is_empty(), "{result:?}");
    }
}

#[test]
fn engine_counts_try_as_failed_when_bridge_could_not_deliver_the_request() {
    let clock = Clock::new();
    let (mut engine, id) = asked(&clock);

    let other = engine.handle(undelivered(id + 1), clock.at(3));
    assert!(calibrations(&other).is_empty(), "another record's failure");
    assert!(matches!(deaf_try(&engine), DeafTry::Asked { .. }));

    let failed = engine.handle(undelivered(id), clock.at(4));
    let want = calibration(clock.at(4).unix_ms, CalibrationOutcome::Undelivered, None);
    assert_eq!(calibrations(&failed), [want]);
    assert_eq!(deaf_try(&engine), DeafTry::Failed);

    let again = engine.handle(undelivered(id), clock.at(5));
    assert!(calibrations(&again).is_empty(), "settled already");
}

#[test]
fn engine_counts_try_as_failed_when_no_answer_comes_in_time() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);
    let due = 2 + ANSWER_WAIT.as_secs();

    let before = engine.handle(Event::Tick, clock.at(due - 1));
    assert!(calibrations(&before).is_empty());
    assert!(matches!(deaf_try(&engine), DeafTry::Asked { .. }));

    let after = engine.handle(Event::Tick, clock.at(due));
    let want = calibration(clock.at(due).unix_ms, CalibrationOutcome::NoAnswer, None);
    assert_eq!(calibrations(&after), [want]);
    assert_eq!(deaf_try(&engine), DeafTry::Failed);
    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48], "the same life");
}

#[test]
fn engine_counts_late_answer_when_node_calibrated_after_the_wait() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);
    engine.handle(Event::Tick, clock.at(7));
    assert_eq!(deaf_try(&engine), DeafTry::Failed);

    // A refusal that comes late changes nothing.
    engine.handle(recalibrated(NODE, Recalibration::RadioOff), clock.at(8));
    assert_eq!(deaf_try(&engine), DeafTry::Failed);

    let late = engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(9));

    assert_eq!(deaf_try(&engine), DeafTry::Done);
    assert!(node_at(&engine, NODE).deaf_channels().is_empty());
    let want = calibration(clock.at(9).unix_ms, CalibrationOutcome::Calibrated, Some(45));
    assert_eq!(calibrations(&late), [want]);
}

#[test]
fn engine_records_answer_when_nobody_asked() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(listening(NODE, &[heard(48, 600, 30, -80)]), clock.at(2));

    let refused = engine.handle(recalibrated(NODE, Recalibration::RadioOff), clock.at(3));
    let dwells =
        |engine: &FleetEngine| node_at(engine, NODE).deaf.pair(48).expect("in the table").dwells;
    assert_eq!((calibrations(&refused).len(), dwells(&engine)), (1, 600));

    let calibrated = engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(4));
    assert_eq!((calibrations(&calibrated).len(), dwells(&engine)), (1, 0), "judged afresh");
    assert_eq!(deaf_try(&engine), DeafTry::None, "its one try is unused");

    let deaf = engine.handle(deaf_on(NODE, 48), clock.at(7));
    assert_eq!(asks(&deaf), [slot_of(NODE)]);
}

#[test]
fn engine_gives_node_its_try_back_when_it_calibrates_before_the_request() {
    // The bridge asks after a boot, whatever this run is owed.
    let clock = Clock::new();
    let mut engine = owing(&clock);

    let answer = engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(6));
    assert_eq!(calibrations(&answer).len(), 1);
    let node = node_at(&engine, NODE);
    assert_eq!((node.deaf_try, node.deaf_tried_on.as_slice()), (DeafTry::None, &[][..]));
    assert!(node.deaf_channels().is_empty());

    engine.handle(heartbeat(NODE, 41), clock.at(CLEAR_AT - 1));
    let idle = engine.handle(Event::Tick, clock.at(CLEAR_AT));
    assert!(asks(&idle).is_empty(), "it is not judged deaf");

    // Deaf again later, it is asked, and once.
    let deaf = engine.handle(deaf_on(NODE, 36), clock.at(CLEAR_AT + 1));
    assert_eq!(asks(&deaf), [slot_of(NODE)]);
    assert_eq!(node_at(&engine, NODE).deaf_tried_on, [36]);
    engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(CLEAR_AT + 2));
    assert_eq!(deaf_try(&engine), DeafTry::Done);
    let again = engine.handle(deaf_on(NODE, 36), clock.at(CLEAR_AT + 5));
    assert_eq!(node_at(&engine, NODE).deaf_channels(), [36]);
    assert!(asks(&again).is_empty());
}

#[test]
fn engine_keeps_owed_try_when_an_unasked_answer_did_not_calibrate() {
    for result in [Recalibration::NotCalibrated, Recalibration::RadioOff, Recalibration::Updating] {
        let clock = Clock::new();
        let mut engine = owing(&clock);

        let answer = engine.handle(recalibrated(NODE, result), clock.at(6));

        assert_eq!(calibrations(&answer).len(), 1, "{result:?}");
        assert_eq!(deaf_try(&engine), owed_at_3(&clock), "{result:?}");
        let node = node_at(&engine, NODE);
        assert_eq!((node.deaf_channels(), node.deaf_tried_on.as_slice()), (vec![48], &[48][..]));
    }
}

#[test]
fn engine_ignores_calibration_answer_when_it_names_another_board_than_the_slots() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);
    let answer = Recalibrated { mac: THIRD, result: Recalibration::Calibrated, took_ms: 45 };

    let batch = engine.handle(rx(NODE, UpType::Recalibrated, &answer.encode()), clock.at(3));

    assert!(calibrations(&batch).is_empty());
    assert!(matches!(deaf_try(&engine), DeafTry::Asked { .. }));
}

#[test]
fn engine_counts_calibration_answer_incompatible_when_node_is_on_another_minor() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(beat_at(NODE, 2, 0, outdated_capabilities(), 0), clock.at(2));
    let before = counters(&engine).incompatible;

    let batch = engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(3));

    assert!(calibrations(&batch).is_empty());
    assert_eq!(counters(&engine).incompatible, before + 1);
}

#[test]
fn engine_counts_try_as_failed_when_link_drops_before_the_answer() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);

    let lost = engine.handle(disconnected("link lost"), clock.at(3));
    engine.handle(connected_board(OTHER, NodeBoard::Carrier14), clock.at(4));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(4));
    let later = engine.handle(listening(NODE, &[heard(48, 10, 1, -80)]), clock.at(6));

    let want = calibration(clock.at(3).unix_ms, CalibrationOutcome::LinkLost, None);
    assert_eq!(calibrations(&lost), [want]);
    assert_eq!(deaf_try(&engine), DeafTry::Failed);
    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48], "no restart seen, so the same life");
    assert!(asks(&later).is_empty(), "the node's one try is used");
}

#[test]
fn engine_counts_try_as_failed_when_node_restarts_before_its_answer() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(heartbeat(NODE, 40), clock.at(2));
    engine.handle(deaf_on(NODE, 48), clock.at(2));

    // The counter falls.
    let restart = engine.handle(heartbeat(NODE, 1), clock.at(5));
    let again = engine.handle(deaf_on(NODE, 48), clock.at(30));

    let want = calibration(clock.at(5).unix_ms, CalibrationOutcome::Restarted, None);
    assert_eq!(calibrations(&restart), [want]);
    assert_eq!(deaf_try(&engine), DeafTry::Failed);
    assert!(asks(&again).is_empty(), "a restart gives no second try");
}

/// [`recovering`] with [`OTHER`] joining at 2 s and [`NODE`] found deaf on 48 at 3 s, so the
/// request is owed until the bridge's calibration of [`OTHER`] is past.
fn owing(clock: &Clock) -> FleetEngine {
    let mut engine = recovering(clock);
    engine.handle(heartbeat(NODE, 40), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(2));
    let batch = engine.handle(deaf_on(NODE, 48), clock.at(3));
    assert!(asks(&batch).is_empty(), "{batch:?}");
    let actions: Vec<_> = deaf_pairs(&batch).iter().map(|pair| pair.action).collect();
    assert_eq!(actions, [DeafAction::Calibrate], "it will be asked");
    assert_eq!(deaf_try(&engine), owed_at_3(clock));
    engine
}

/// [`NODE`]'s try in [`owing`], owed since the verdict.
fn owed_at_3(clock: &Clock) -> DeafTry {
    DeafTry::Owed { since_ms: clock.at(3).unix_ms }
}

/// When [`owing`]'s request may go: [`BOOT_QUIET`] past the join at 2 s.
const CLEAR_AT: u64 = 2 + BOOT_QUIET.as_secs();

#[test]
fn engine_holds_request_when_another_node_joined_moments_ago() {
    let clock = Clock::new();
    let mut engine = owing(&clock);
    engine.handle(heartbeat(NODE, 41), clock.at(CLEAR_AT - 5));

    let held = engine.handle(Event::Tick, clock.at(CLEAR_AT - 1));
    let sent = engine.handle(Event::Tick, clock.at(CLEAR_AT));

    assert!(asks(&held).is_empty());
    assert_eq!(asks(&sent), [slot_of(NODE)]);
}

#[test]
fn engine_holds_request_when_another_node_restarted_moments_ago() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(heartbeat(OTHER, 40), clock.at(1));
    engine.handle(heartbeat(OTHER, 1), clock.at(20));

    let judged = engine.handle(deaf_on(NODE, 48), clock.at(21));
    let clear = 20 + BOOT_QUIET.as_secs();
    engine.handle(heartbeat(NODE, 2), clock.at(clear - 1));
    let held = engine.handle(Event::Tick, clock.at(clear - 1));
    let sent = engine.handle(Event::Tick, clock.at(clear));

    assert!(asks(&judged).is_empty() && asks(&held).is_empty());
    assert_eq!(asks(&sent), [slot_of(NODE)]);
}

#[test]
fn engine_holds_request_when_another_minors_node_joined_moments_ago() {
    // It may be calibrating after its boot, as this build's nodes are.
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(beat_at(OTHER, 1, 0, outdated_capabilities(), 0), clock.at(2));

    let judged = engine.handle(deaf_on(NODE, 48), clock.at(3));
    engine.handle(beat_at(OTHER, 2, 0, outdated_capabilities(), 0), clock.at(12));
    engine.handle(heartbeat(NODE, 2), clock.at(12));
    let sent = engine.handle(Event::Tick, clock.at(CLEAR_AT));

    assert!(asks(&judged).is_empty());
    assert_eq!(asks(&sent), [slot_of(NODE)], "its later heartbeats hold nothing");
}

#[test]
fn engine_adds_channel_to_owed_request_when_it_turns_deaf_too() {
    let clock = Clock::new();
    let mut engine = owing(&clock);

    let more = engine.handle(deaf_on(NODE, 36), clock.at(8));
    engine.handle(heartbeat(NODE, 41), clock.at(8));
    let sent = engine.handle(Event::Tick, clock.at(CLEAR_AT));

    let actions: Vec<_> = deaf_pairs(&more).iter().map(|pair| pair.action).collect();
    assert_eq!(actions, [DeafAction::Calibrate]);
    assert_eq!(node_at(&engine, NODE).deaf_tried_on, [36, 48], "in scan-table order");
    assert_eq!(asks(&sent), [slot_of(NODE)], "one request for both");
}

#[test]
fn engine_holds_owed_request_when_link_is_down() {
    let clock = Clock::new();
    let mut engine = owing(&clock);

    let lost = engine.handle(disconnected("link lost"), clock.at(4));
    let down = engine.handle(Event::Tick, clock.at(CLEAR_AT));
    assert!(calibrations(&lost).is_empty() && asks(&down).is_empty());
    assert_eq!(deaf_try(&engine), owed_at_3(&clock));

    // Any node may have restarted meanwhile, so the hold starts over at the connect.
    let connect = CLEAR_AT + 1;
    engine.handle(connected_board(OTHER, NodeBoard::Carrier14), clock.at(connect));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(connect));
    engine.handle(heartbeat(NODE, 41), clock.at(connect + 3));
    let clear = connect + BOOT_QUIET.as_secs();
    let held = engine.handle(Event::Tick, clock.at(clear - 1));
    let back = engine.handle(Event::Tick, clock.at(clear));
    assert!(asks(&held).is_empty());
    assert_eq!(asks(&back), [slot_of(NODE)]);
}

#[test]
fn engine_gives_node_its_try_back_when_reconnect_shows_it_restarted() {
    let clock = Clock::new();
    let mut engine = owing(&clock);
    engine.handle(disconnected("link lost"), clock.at(4));
    engine.handle(connected_board(OTHER, NodeBoard::Carrier14), clock.at(20));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(20));

    let before = engine.handle(Event::Tick, clock.at(21));
    let restart = engine.handle(heartbeat(NODE, 1), clock.at(24));
    assert!(asks(&before).is_empty(), "no heartbeat has said it restarted");
    assert!(calibrations(&restart).is_empty(), "nothing was asked");
    assert_eq!(deaf_try(&engine), DeafTry::None);

    // Deaf in its new life, it is asked once the bridge's calibration of it is past.
    engine.handle(deaf_on(NODE, 48), clock.at(30));
    engine.handle(heartbeat(NODE, 2), clock.at(30));
    let sent = engine.handle(Event::Tick, clock.at(24 + BOOT_QUIET.as_secs()));
    assert_eq!(asks(&sent), [slot_of(NODE)]);
}

#[test]
fn engine_keeps_owed_request_when_node_has_left_the_bus() {
    let clock = Clock::new();
    let mut engine = owing(&clock);
    engine.handle(heartbeat(OTHER, 40), clock.at(5));
    BRIDGE_SCAN.set(ScanMode::Wifi);
    engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(6));

    let absent = engine.handle(Event::Tick, clock.at(CLEAR_AT));
    assert!(asks(&absent).is_empty() && calibrations(&absent).is_empty());
    assert_eq!(deaf_try(&engine), owed_at_3(&clock));

    // Back on the bus in the same life, while another node's restart holds every request.
    let restart = CLEAR_AT + 1;
    engine.handle(heartbeat(OTHER, 1), clock.at(restart));
    engine.handle(heartbeat(NODE, 41), clock.at(restart + 1));
    let clear = restart + BOOT_QUIET.as_secs();
    let held = engine.handle(Event::Tick, clock.at(clear - 1));
    let sent = engine.handle(Event::Tick, clock.at(clear));
    assert!(asks(&held).is_empty());
    assert_eq!(asks(&sent), [slot_of(NODE)]);
}

#[test]
fn engine_asks_next_owed_node_when_the_first_has_left_the_bus() {
    let clock = Clock::new();
    let mut engine = owing(&clock);
    assert!(slot_of(NODE) < slot_of(OTHER));
    engine.handle(deaf_on(OTHER, 48), clock.at(5));
    BRIDGE_SCAN.set(ScanMode::Wifi);
    engine.handle(slots_status(ChannelPool::Us, without(NODE)), clock.at(6));
    engine.handle(heartbeat(OTHER, 2), clock.at(7));

    let sent = engine.handle(Event::Tick, clock.at(CLEAR_AT));

    assert_eq!(asks(&sent), [slot_of(OTHER)]);
    assert_eq!(deaf_try(&engine), owed_at_3(&clock), "still owed");
}

#[test]
fn engine_holds_owed_request_when_run_stops_its_scan() {
    // A quit stops the scan and reads on until the bridge says it stopped.
    let clock = Clock::new();
    let mut engine = owing(&clock);

    engine.handle(Event::Command(Command::StopScan), clock.at(4));
    let after = engine.handle(Event::Tick, clock.at(CLEAR_AT));

    assert!(asks(&after).is_empty());
}

#[test]
fn engine_gives_node_its_try_back_when_it_restarts_before_the_request() {
    let clock = Clock::new();
    let mut engine = owing(&clock);

    let restart = engine.handle(heartbeat(NODE, 1), clock.at(5));
    let node = node_at(&engine, NODE);
    assert_eq!((node.deaf_try, node.deaf_tried_on.as_slice()), (DeafTry::None, &[][..]));
    assert!(calibrations(&restart).is_empty(), "nothing was asked");
    let idle = engine.handle(Event::Tick, clock.at(25));
    assert!(asks(&idle).is_empty(), "its verdict went with its counts");

    engine.handle(heartbeat(NODE, 2), clock.at(26));
    let deaf = engine.handle(deaf_on(NODE, 36), clock.at(26));
    assert_eq!(asks(&deaf), [slot_of(NODE)]);
    assert_eq!(node_at(&engine, NODE).deaf_tried_on, [36]);
}

#[test]
fn engine_keeps_requests_apart_when_two_nodes_are_deaf() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(heartbeat(OTHER, 1), clock.at(1));
    assert!(slot_of(NODE) < slot_of(OTHER));
    engine.handle(deaf_on(OTHER, 48), clock.at(9));
    engine.handle(deaf_on(NODE, 48), clock.at(10));
    engine.handle(heartbeat(OTHER, 2), clock.at(10));
    engine.handle(heartbeat(NODE, 2), clock.at(10));
    let clear = 1 + BOOT_QUIET.as_secs();

    // Both are owed: the lower slot goes first, though it was judged second.
    let first = engine.handle(Event::Tick, clock.at(clear));
    assert_eq!(asks(&first), [slot_of(NODE)]);
    let waiting = engine.handle(Event::Tick, clock.at(clear + 2));
    assert!(asks(&waiting).is_empty(), "the first is unanswered");

    let at = clock.at(clear + 3);
    let answered = engine.handle(recalibrated(NODE, Recalibration::Calibrated), at);
    assert!(asks(&answered).is_empty());
    let second = engine.handle(Event::Tick, at);
    assert_eq!(asks(&second), [slot_of(OTHER)]);
}

#[test]
fn engine_leaves_gap_between_requests_when_the_first_is_answered_at_once() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);
    engine.handle(heartbeat(OTHER, 1), clock.at(1));
    engine.handle(deaf_on(OTHER, 48), clock.at(9));
    engine.handle(deaf_on(NODE, 48), clock.at(10));
    engine.handle(heartbeat(OTHER, 2), clock.at(10));
    engine.handle(heartbeat(NODE, 2), clock.at(10));
    let later = |ms: u64| {
        let now = clock.at(1 + BOOT_QUIET.as_secs());
        let unix_ms = now.unix_ms + i64::try_from(ms).expect("a second or so");
        Now { mono: now.mono + Duration::from_millis(ms), unix_ms }
    };
    let gap = u64::try_from(ASK_GAP.as_millis()).expect("a second");

    let first = asks_by_id(&engine.handle(Event::Tick, later(0)));
    engine.handle(recalibrated(NODE, Recalibration::Calibrated), later(100));
    let held = engine.handle(Event::Tick, later(gap - 1));
    let second = asks_by_id(&engine.handle(Event::Tick, later(gap)));

    assert!(asks(&held).is_empty());
    let ([(one, id)], [(two, next)]) = (&first[..], &second[..]) else {
        panic!("{first:?} {second:?}")
    };
    assert_eq!((*one, *two), (slot_of(NODE), slot_of(OTHER)));
    assert_ne!(id, next, "each request its own id");
}

#[test]
fn engine_ends_life_without_spending_the_try_when_operator_power_cycles_a_node() {
    let clock = Clock::new();
    let mut engine = owing(&clock);
    let slot = slot_of(NODE);

    let failed = engine.handle(power_cycled(slot, PowerOutcome::Failed), clock.at(4));
    assert_eq!(node_at(&engine, NODE).deaf_channels(), [48], "not switched, so the same life");
    let done = engine.handle(power_cycled(slot, PowerOutcome::Done), clock.at(5));

    let want = |outcome, at: u64| PowerCycled { rx_at_ms: clock.at(at).unix_ms, slot, outcome };
    assert_eq!(cycle_answers(&failed), [want(PowerOutcome::Failed, 4)]);
    assert_eq!(cycle_answers(&done), [want(PowerOutcome::Done, 5)]);
    let node = node_at(&engine, NODE);
    assert!(node.deaf_channels().is_empty(), "a new life");
    assert_eq!(node.deaf_try, DeafTry::None);
}

#[test]
fn engine_keeps_done_try_when_operator_power_cycles_a_node_still_deaf() {
    let clock = Clock::new();
    let (mut engine, _) = asked(&clock);
    engine.handle(recalibrated(NODE, Recalibration::Calibrated), clock.at(3));
    engine.handle(deaf_on(NODE, 48), clock.at(10));

    engine.handle(power_cycled(slot_of(NODE), PowerOutcome::Done), clock.at(11));

    assert_eq!(deaf_try(&engine), DeafTry::Done);
    assert!(node_at(&engine, NODE).deaf_channels().is_empty());
}

#[test]
fn engine_records_deaf_pair_with_its_counts_when_judged() {
    let clock = Clock::new();
    let mut engine = recovering(&clock);

    let batch = engine.handle(listening(NODE, &[heard(48, 1_200, 75, -82)]), clock.at(2));

    let want = DeafPair {
        rx_at_ms: clock.at(2).unix_ms,
        slot: slot_of(NODE),
        node_mac: NODE,
        channel: 48,
        dwells: 1_200,
        frames: 75,
        weakest_rssi: Some(-82),
        tier: DeafTier::Frames,
        action: DeafAction::Calibrate,
    };
    assert_eq!(deaf_pairs(&batch), [want]);
}

#[test]
fn verdict_judges_nothing_when_channel_is_outside_the_scan_table() {
    assert_eq!(verdict(14, DEAF_MIN_DWELLS, DEAF_MIN_FRAMES, Some(-80)), None);
    assert_eq!(verdict(200, DEAF_MIN_DWELLS, DEAF_MIN_FRAMES, Some(-80)), None);
    assert_eq!(
        verdict(48, DEAF_MIN_DWELLS, DEAF_MIN_FRAMES, Some(DEAF_FLOOR_5GHZ)),
        Some(Verdict::Deaf)
    );
    assert_eq!(
        verdict(1, DEAF_MIN_DWELLS, DEAF_MIN_FRAMES, Some(DEAF_FLOOR_2GHZ)),
        Some(Verdict::Deaf)
    );
}
