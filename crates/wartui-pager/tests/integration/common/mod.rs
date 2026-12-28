//! Snapshots the screens are drawn from, shared by the tests and `examples/render.rs`, after the
//! terminal view's fixtures (`crates/wartui/src/tui/fixtures.rs`).

#![allow(dead_code)]

pub mod streets;

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use jiff::civil::{date, time};
use tracing::Dispatch;
use tracing::subscriber::NoSubscriber;
use wartui_app::ops::{LinkError, PairFailure, PairStep, Paired, Refusal};
use wartui_app::settings::Link;
use wartui_app::view::{CaptureStats, Fault, LinkFault, LinkFaultKind, Note, RejectsFrom, View};
use wartui_bridge::ble::Advertiser;
use wartui_bridge::{BridgeCore, BridgeInfo, TransportError, reasons};
use wartui_core::engine::{
    BridgeStatus, Counters, NodeState, NodeView, Now, Snapshot, SourceView, StoreStats,
    WifiBandEstimates, WriteFailure,
};
use wartui_core::gps::{GpsCounters, GpsStatus, GpsView};
use wartui_core::health::Health;
use wartui_core::nmea::{Constellation, FixMode, Satellite, Sky};
use wartui_core::position::{Fix, PositionSource};
use wartui_core::record::{HostLink, SourceId, SourceKind, SourceRadio};
use wartui_core::source::SourceState;
use wartui_core::space::{RESERVE, WARN};
use wartui_proto::bus::{
    Board, Capabilities, DieTemp, NODE_VERSION, NodeBoard, Slot, Vdd, Version,
};
use wartui_proto::fleet::{ScanMode, Share};
use wartui_proto::link::{
    BRIDGE_VERSION, BluetoothStatus, End, HostOwner, LoopPhase, Standing, Trial,
};
use wartui_proto::plan::{ChannelPool, ChannelSet, IndexRun, NUM_SCAN_CHANNELS, PlanSettings};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::SdSpeed;

/// The fixtures' wall-clock start, in unix milliseconds.
pub const EPOCH_MS: i64 = 1_777_642_477_000;

/// The boards the screens are drawn for: none, and the 14-node carrier.
pub const BOARDS: [NodeBoard; 2] = [NodeBoard::NoCarrier, NodeBoard::Carrier14];

/// The fleet sizes the screens are drawn at.
pub const SIZES: [u8; 4] = [0, 1, 7, 14];

/// Register a dispatcher that wants no line, once and for the whole run. A test calls it before it
/// captures the log with a scoped subscriber.
///
/// With one dispatcher registered, tracing asks only the thread that first reaches a line whether
/// it is wanted. A thread with no subscriber says never, and a capture on another thread loses the
/// line. `wartui-bridge`'s `src/log_capture.rs` has the reasoning in full.
pub fn anchor_log() {
    static ANCHOR: OnceLock<Dispatch> = OnceLock::new();
    ANCHOR.get_or_init(|| Dispatch::new(NoSubscriber::default()));
}

/// What the view draws of `snapshot` for a run over USB.
pub fn view(snapshot: &Snapshot) -> View {
    View::of(snapshot, Link::Usb)
}

/// How a node in a fixture fleet stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Heartbeating and holding its channels.
    Alive,
    /// Holding channels its heartbeat does not yet carry.
    Pending,
    /// Holding the Bluetooth scan.
    Bluetooth,
    /// Restarted twice under the capture, hot and with its supply dropped.
    Rebooted,
    /// Heartbeating and given no share.
    Stale,
    /// Its slot absent from the device's `Status`.
    OffBus,
    /// Heard only through sightings.
    NoHeartbeat,
    /// First heard under two heartbeats ago.
    Starting,
    /// A minor behind this build.
    NeedsUpdate,
    /// A minor ahead of this build.
    HostBehind,
}

/// The kind of node each slot of a fixture fleet holds, in slot order: one of each, then alive.
const KINDS: [Kind; 14] = [
    Kind::Alive,
    Kind::Pending,
    Kind::Rebooted,
    Kind::Alive,
    Kind::Stale,
    Kind::Alive,
    Kind::Bluetooth,
    Kind::Alive,
    Kind::OffBus,
    Kind::NeedsUpdate,
    Kind::Alive,
    Kind::NoHeartbeat,
    Kind::HostBehind,
    Kind::Starting,
];

/// A node of `kind` in slot byte `slot`, with `sightings`.
pub fn node(slot: u8, kind: Kind, sightings: u64) -> NodeView {
    let now = Now { mono: Instant::now(), unix_ms: EPOCH_MS };
    let mut state = NodeState::new(Slot::from_u8(slot).expect("a slot"), now);
    state.mac = Some([0x02, 0x00, 0x5E, 0x10, 0x57, 0x80 + slot]);
    state.last_seen_ms = EPOCH_MS + 60_000;
    state.last_heartbeat = Some(now.mono);
    state.counter = Some(174);
    state.heartbeats = 12;
    state.observations = sightings;
    state.die_temp = DieTemp::from_c(41);
    state.capabilities = Some(Capabilities::here(Board::Esp32c5));
    let mut view = NodeView {
        state,
        alive: true,
        on_bus: true,
        assignable: true,
        share: None,
        adopted: false,
        starting: false,
    };
    let caps = Capabilities::here(Board::Esp32c5);
    match kind {
        Kind::Alive => give(&mut view, ChannelSet::from_run(IndexRun::new(0, 10)), true),
        Kind::Pending => give(&mut view, ChannelSet::from_run(IndexRun::new(14, 38)), false),
        Kind::Bluetooth => give(&mut view, ChannelSet::empty(), true),
        Kind::Rebooted => {
            view.state.reboots = 2;
            view.state.die_temp = DieTemp::from_c(74);
            view.state.vdd_baseline = Vdd::from_mv(3_300);
            view.state.vdd = Vdd::from_mv(3_100);
            view.state.batches_lost = 3;
            give(&mut view, ChannelSet::from_run(IndexRun::new(11, 13)), true);
        }
        Kind::Stale => view.assignable = false,
        Kind::OffBus => {
            view.on_bus = false;
            view.assignable = false;
        }
        Kind::NoHeartbeat => {
            view.state.mac = None;
            view.state.capabilities = None;
            view.state.last_heartbeat = None;
            view.state.die_temp = DieTemp::NONE;
            view.alive = false;
            view.assignable = false;
        }
        Kind::Starting => {
            view.starting = true;
            view.assignable = false;
        }
        Kind::NeedsUpdate | Kind::HostBehind => {
            let version = if kind == Kind::NeedsUpdate {
                wartui_bridge::sim::minor_behind(NODE_VERSION)
            } else {
                Version { minor: NODE_VERSION.minor + 1, ..NODE_VERSION }
            };
            view.state.capabilities = Some(Capabilities { version, ..caps });
            view.state.last_heartbeat = None;
            view.alive = false;
            view.assignable = false;
        }
    }
    view
}

/// Give `view` `channels`, or the Bluetooth scan when empty, adopted or not.
fn give(view: &mut NodeView, channels: ChannelSet, adopted: bool) {
    let slot = view.state.slot;
    view.share = Some(Share { slot, epoch: 9, ble: channels.is_empty(), channels });
    view.adopted = adopted;
    if adopted {
        view.state.held_epoch = Some(9);
    }
}

/// A capture a minute in on a device on `board`: the link up, scanning Wi-Fi, a fixed position,
/// no node and no fault.
pub fn running(board: NodeBoard) -> Snapshot {
    Snapshot {
        bridge: Some(BridgeInfo {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x96, 0xC4],
            fw_version: "0.1.0".to_owned(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 1_000,
            node_board: board,
            radio: None,
            image: None,
            version: BRIDGE_VERSION,
            trial: wartui_proto::link::Trial::Settled,
        }),
        incompatible: None,
        link_up: true,
        link_error: None,
        link_cause: None,
        pool: Some(ChannelPool::All),
        planner: Some(PlanSettings::DEFAULT),
        scan: Some(ScanMode::Wifi),
        scans_bluetooth: false,
        ble_slot: None,
        wardrive_esp: Some(false),
        sd_log: Some(true),
        sd_speed: Some(SdSpeed::Mhz8),
        unreachable: ChannelSet::empty(),
        nodes: Vec::new(),
        alive: 0,
        assignable: 0,
        needs_update: 0,
        host_behind: 0,
        tail: Vec::new(),
        unique_wifi_aps: 0,
        unique_wifi_aps_by_band: WifiBandEstimates::default(),
        unique_ble_aps: 0,
        unique_cells: 0,
        wifi_by_channel: [0; NUM_SCAN_CHANNELS as usize],
        counters: Counters::default(),
        sources: Vec::new(),
        store: StoreStats::default(),
        bridge_status: Some(BridgeStatus {
            rx_count: 0,
            dropped_tx: 0,
            dropped_since_attach: 0,
            uptime_ms: 60_000,
            fan: None,
            sd: None,
            bluetooth: BluetoothStatus { owner: HostOwner::Usb, ..BluetoothStatus::default() },
            health: Default::default(),
        }),
        started_at_ms: EPOCH_MS,
        now_ms: EPOCH_MS + 2_537_000,
        position: Fix {
            lat: Some(37.7749),
            lon: Some(-122.4194),
            alt: Some(16.0),
            accuracy: None,
            source: PositionSource::Static,
            at_ms: None,
        },
        gps: None,
        platform: None,
        excluded_ssids: Vec::new(),
        gps_rate_hz: wartui_core::ubx::DEFAULT_RATE_HZ,
        power_answer: None,
        sd_answer: None,
        awaiting_fix: false,
        // The Pager's battery gauge, as its About menu shows it.
        host: Health { battery_pct: Some(56), soc_temp_mc: Some(56_600), ..Health::default() },
        free_bytes: Some(3 << 30),
        stopping: None,
    }
}

/// [`running`] with `n` nodes from slot A1 up, one of each kind first, and their totals.
pub fn fleet_of(n: u8, board: NodeBoard) -> Snapshot {
    let nodes: Vec<NodeView> = (0..n)
        .map(|slot| node(slot, KINDS[usize::from(slot)], 300 + u64::from(slot) * 1_234))
        .collect();
    let sightings: u64 = nodes.iter().map(|node| node.state.observations).sum();
    let bluetooth = nodes.iter().any(|node| node.share.is_some_and(|share| share.ble));
    Snapshot {
        alive: nodes.iter().filter(|node| node.alive).count(),
        assignable: nodes.iter().filter(|node| node.assignable).count(),
        scan: Some(if bluetooth { ScanMode::WifiBluetooth } else { ScanMode::Wifi }),
        scans_bluetooth: bluetooth,
        ble_slot: bluetooth.then(|| Slot::from_u8(6)).flatten(),
        counters: Counters {
            frames: sightings / 3,
            observations: sightings,
            wifi_observations: sightings * 4 / 5,
            ble_observations: sightings / 5,
            heartbeats: u64::from(n) * 500,
            ..Counters::default()
        },
        store: StoreStats { written: sightings, ..StoreStats::default() },
        unique_wifi_aps: sightings / 7,
        unique_wifi_aps_by_band: WifiBandEstimates {
            ghz2_4: sightings / 12,
            ghz5: sightings / 20,
            ghz6: sightings / 138,
        },
        unique_ble_aps: sightings / 20,
        nodes,
        ..running(board)
    }
}

/// [`running`] with `n` nodes from slot A1 up, every one alive and holding its channels, on Wi-Fi
/// alone.
pub fn all_alive(n: u8, board: NodeBoard) -> Snapshot {
    let nodes: Vec<NodeView> =
        (0..n).map(|slot| node(slot, Kind::Alive, 300 + u64::from(slot) * 1_234)).collect();
    Snapshot {
        alive: nodes.len(),
        assignable: nodes.len(),
        scan: Some(ScanMode::Wifi),
        scans_bluetooth: false,
        ble_slot: None,
        nodes,
        ..fleet_of(n, board)
    }
}

/// The widest of everything: fourteen nodes that need an update or have no heartbeat, sightings
/// near `u64`'s limit, the link down with a long reason, every fault and note at once, and
/// totals as large as they go.
pub fn longest() -> Snapshot {
    let nodes: Vec<NodeView> = (0..14)
        .map(|slot| {
            let kind = if slot % 2 == 0 { Kind::NeedsUpdate } else { Kind::NoHeartbeat };
            node(slot, kind, u64::MAX - u64::from(slot))
        })
        .collect();
    let mut snapshot = Snapshot {
        nodes,
        link_up: false,
        link_error: Some(LONG_REASON.to_owned()),
        needs_update: 7,
        counters: Counters {
            frames: u64::MAX,
            observations: u64::MAX,
            wifi_observations: u64::MAX,
            ble_observations: u64::MAX,
            cell_observations: u64::MAX,
            heartbeats: u64::MAX,
            undecodable: u64::MAX,
            incompatible: u64::MAX,
            garbled: u64::MAX,
            batches_lost: u64::MAX,
            duplicate_batches: u64::MAX,
            wifi_refused: u64::MAX,
            ble_refused: u64::MAX,
        },
        store: StoreStats {
            written: u64::MAX,
            dropped: u64::MAX,
            failed: u64::MAX,
            failure: Some(WriteFailure::Full),
        },
        unique_wifi_aps: u64::MAX,
        unique_wifi_aps_by_band: WifiBandEstimates {
            ghz2_4: u64::MAX,
            ghz5: u64::MAX,
            ghz6: u64::MAX,
        },
        unique_ble_aps: u64::MAX,
        unique_cells: u64::MAX,
        unreachable: ChannelSet::from_run(IndexRun::new(0, 41)),
        scan: Some(ScanMode::WifiBluetooth),
        scans_bluetooth: true,
        position: Fix::none(),
        ..running(NodeBoard::Carrier14)
    };
    snapshot.now_ms = snapshot.started_at_ms + 359_999_000;
    snapshot
}

/// A transport's account of a failure, longer than any screen line: the text of
/// `TransportError::AmbiguousName`, which the Pager shows as it is.
pub const LONG_REASON: &str = "several attached wartui devices end with C4 (02:00:5E:10:96:C4, \
    02:00:5E:10:44:C4); name one by more of its address";

/// A stack's own words, which no line on the Pager's screen shows.
pub const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

/// Every kind of fault, with long figures.
pub fn every_fault() -> Vec<Fault> {
    let v = BRIDGE_VERSION;
    let newer = Version { major: v.major + 1, ..v };
    vec![
        Fault::BridgeIncompatible {
            bridge: newer,
            host: v,
            standing: Standing::Apart { older: End::Host },
        },
        Fault::BridgeIncompatible {
            bridge: Version::new(0, 0, 9),
            host: v,
            standing: Standing::Apart { older: End::Bridge },
        },
        Fault::BridgeIncompatible { bridge: v, host: v, standing: Standing::OtherBuild },
        Fault::LinkDown(LinkFault { kind: LinkFaultKind::Other, detail: LONG_REASON.to_owned() }),
        Fault::WriteFailed { rows: u64::MAX, failure: WriteFailure::Full },
        Fault::WriteFailed { rows: u64::MAX, failure: WriteFailure::Other },
        Fault::StoreDropped { rows: u64::MAX },
        Fault::Unswept { pool: ChannelPool::All, channels: vec![36, 40, 44, 48, 149, 153, 165] },
        Fault::GpsUnreadable { reason: "/dev/ttyACM1: device disconnected".to_owned() },
        Fault::GpsRejects { lines: 1_234, from: RejectsFrom::Bridge },
        Fault::GpsRejects { lines: 1_234, from: RejectsFrom::PinnedBaud },
        Fault::GpsRejects {
            lines: 1_234,
            from: RejectsFrom::Port { port: "/dev/ttyACM1".to_owned(), baud: 115_200 },
        },
        Fault::GpsRejects { lines: 1_234, from: RejectsFrom::Unknown },
        Fault::Undecodable { frames: 12 },
        Fault::Garbled { frames: 5 },
        Fault::Incompatible { frames: 2 },
        Fault::BridgeDropped { frames: 1_300 },
        Fault::BridgeRestarted { cause: ResetCause::Watchdog },
        Fault::FanStopped { duty_pct: 40 },
        Fault::NodeRestarted { node: "N14".to_owned(), cause: ResetCause::Brownout, times: 3 },
        Fault::StillDeaf {
            node: "N14".to_owned(),
            channels: vec![48, 64, 100],
            recalibrated: true,
        },
        Fault::StillDeaf { node: "N14".to_owned(), channels: vec![48], recalibrated: false },
    ]
}

/// Every kind of note.
pub fn every_note() -> Vec<Note> {
    vec![
        Note::LowSpace { free: WARN - 1, reserve: RESERVE },
        Note::BufferFull { wifi: 1_234_567, bluetooth: 89 },
        Note::UsbHoldsBridge,
        Note::WaitingOnPairing { notice: reasons::pairing_notice("9D:6C", false) },
        Note::WaitingOnReady { notice: reasons::ready_notice("9D:6C") },
        Note::BridgeMinorApart {
            bridge: Version::new(0, 1, 0),
            host: Version::new(0, 2, 0),
            older: End::Bridge,
        },
        Note::DeafRecalibrated { node: "N14".to_owned(), channels: vec![48, 64] },
    ]
}

/// A seven-node fleet's view once per fault, with that fault first and a note behind it.
pub fn with_each_fault() -> Vec<View> {
    let base = view(&fleet_of(7, NodeBoard::Carrier14));
    every_fault()
        .into_iter()
        .map(|fault| View {
            faults: vec![fault, Fault::Garbled { frames: 5 }],
            notes: vec![Note::UsbHoldsBridge],
            ..base.clone()
        })
        .collect()
}

/// [`longest`]'s view, with every fault and note.
pub fn longest_view() -> View {
    View { faults: every_fault(), notes: every_note(), ..view(&longest()) }
}

/// A fourteen-node fleet with the Pager's own radios beside it at their longest: its Wi-Fi
/// recording as many sightings as a count holds, and its Bluetooth not allowed. Each calls itself
/// `wlan9`, which no screen shows.
pub fn with_sources() -> Snapshot {
    let source = |id, radio, state, recorded| SourceView {
        id: SourceId(id),
        kind: SourceKind::Pager,
        radio,
        name: "wlan9".to_owned(),
        state,
        recorded,
        deduplicated: 0,
        excluded: 0,
        dropped: 0,
        refused: 0,
        has_bluetooth: false,
    };
    Snapshot {
        sources: vec![
            source(2, SourceRadio::Wifi, SourceState::Running, u64::MAX),
            source(3, SourceRadio::Bluetooth, SourceState::Refused, 0),
        ],
        ..fleet_of(14, NodeBoard::Carrier14)
    }
}

/// A capture on the Pager's radios alone, with no device, each in `wifi`'s and `bluetooth`'s state,
/// started with Bluetooth when it has one, a fix from a receiver on the USB-A port. As its engine
/// leaves it: no device, link, node, plan or scan reported.
pub fn without_device(wifi: SourceState, bluetooth: Option<SourceState>) -> Snapshot {
    let mut sources = with_sources().sources;
    sources[0].state = wifi;
    sources[0].recorded = 41_204;
    match bluetooth {
        Some(state) => {
            sources[1].state = state;
            sources[1].recorded = if state == SourceState::Running { 9_310 } else { 0 };
        }
        None => sources.truncate(1),
    }
    let ble: u64 = sources.iter().skip(1).map(|source| source.recorded).sum();
    let gps = on_usb(with_sky(9));
    Snapshot {
        bridge: None,
        link_up: false,
        pool: None,
        planner: None,
        scan: None,
        scans_bluetooth: bluetooth.is_some(),
        wardrive_esp: None,
        sd_log: None,
        sd_speed: None,
        bridge_status: None,
        sources,
        counters: Counters {
            observations: 41_204 + ble,
            wifi_observations: 41_204,
            ble_observations: ble,
            ..Counters::default()
        },
        store: StoreStats { written: 41_204 + ble, ..StoreStats::default() },
        unique_wifi_aps: 4_812,
        unique_wifi_aps_by_band: WifiBandEstimates { ghz2_4: 2_306, ghz5: 2_231, ghz6: 275 },
        unique_ble_aps: ble / 14,
        position: gps.position,
        gps: gps.gps,
        ..running(NodeBoard::NoCarrier)
    }
}

/// `snapshot`, [`without_device`]'s, while the start waits for a fix: every source off, and nothing
/// recorded.
pub fn awaiting_fix(snapshot: Snapshot) -> Snapshot {
    let mut waiting = searching(snapshot);
    for source in &mut waiting.sources {
        (source.state, source.recorded) = (SourceState::Off, 0);
    }
    Snapshot {
        awaiting_fix: true,
        counters: Counters::default(),
        store: StoreStats::default(),
        unique_wifi_aps: 0,
        unique_wifi_aps_by_band: WifiBandEstimates::default(),
        unique_ble_aps: 0,
        ..waiting
    }
}

/// The view of `snapshot` for a run with no device.
pub fn no_device(snapshot: &Snapshot) -> View {
    View::of(snapshot, HostLink::None)
}

/// What a capture over [`fleet_of`] fourteen nodes counted, started with Bluetooth when
/// `bluetooth`. Without it no Bluetooth is counted.
pub fn stopped_stats(bluetooth: bool) -> CaptureStats {
    let mut snapshot = fleet_of(14, NodeBoard::Carrier14);
    snapshot.scans_bluetooth = bluetooth;
    if !bluetooth {
        snapshot.unique_ble_aps = 0;
        snapshot.counters.ble_observations = 0;
    }
    CaptureStats::of(&snapshot)
}

/// Everything a stopped capture counts at its longest: [`longest`]'s totals and time, and
/// [`with_sources`]' radios, both kept from scanning.
pub fn longest_stats() -> CaptureStats {
    let mut sources = view(&with_sources()).sources;
    sources[0].state = SourceState::RadioOff;
    CaptureStats { sources, ..CaptureStats::of(&longest()) }
}

/// A seven-node fleet with the device's receiver holding a 3D DGPS fix, `in_view` GPS satellites,
/// the first eight of them used.
pub fn with_sky(in_view: u16) -> Snapshot {
    let mut snapshot = fleet_of(7, NodeBoard::Carrier14);
    snapshot.position = Fix {
        lat: Some(48.1173),
        lon: Some(11.5167),
        alt: Some(545.4),
        accuracy: None,
        source: PositionSource::Gps,
        at_ms: Some(snapshot.now_ms),
    };
    snapshot.gps = Some(GpsView {
        status: GpsStatus::Fixed { satellites: Some(8) },
        counters: GpsCounters { sentences: 1_234, fixes: 400, rejected: 0 },
        last_fix_ms: Some(snapshot.now_ms),
        settled: None,
        pinned_baud: false,
        sky: Sky {
            quality: Some(2),
            mode: Some(FixMode::ThreeD),
            used_count: Some(8),
            time: Some(time(15, 40, 12, 0)),
            date: Some(date(2026, 10, 10)),
            lat: Some(48.1173),
            lon: Some(11.5167),
            alt: Some(545.4),
            hdop: Some(0.9),
            speed_kmh: Some(42.3),
            satellites: (1..=in_view)
                .map(|prn| Satellite {
                    system: if prn % 3 == 0 { Constellation::Galileo } else { Constellation::Gps },
                    prn,
                    snr: u8::try_from(46_u16.saturating_sub(prn)).ok(),
                    used: prn <= 8,
                })
                .collect(),
        },
        heard_ms: Some(snapshot.now_ms - 500),
        max_age: Duration::from_secs(5),
        via_bridge: true,
        rate_hz: None,
        written_rate_hz: None,
        rate_below_since_ms: None,
    });
    snapshot
}

/// `snapshot`, its receiver read on the Pager's USB-A port in place of the device's.
pub fn on_usb(mut snapshot: Snapshot) -> Snapshot {
    let gps = snapshot.gps.as_mut().expect("a receiver");
    gps.via_bridge = false;
    gps.settled = Some(("/dev/ttyUSB0".to_owned(), 115_200));
    snapshot
}

/// `snapshot`, its receiver sending sentences with no fix, and no position.
pub fn searching(mut snapshot: Snapshot) -> Snapshot {
    let gps = snapshot.gps.as_mut().expect("a receiver");
    gps.status = GpsStatus::Searching;
    gps.sky = Sky { mode: Some(FixMode::NoFix), ..Sky::default() };
    snapshot.position = Fix {
        lat: None,
        lon: None,
        alt: None,
        accuracy: None,
        source: PositionSource::None,
        at_ms: None,
    };
    snapshot
}

/// The view of `snapshot` over Bluetooth, the MTU not heard yet.
pub fn over_bluetooth(snapshot: &Snapshot) -> View {
    View::of(snapshot, Link::Bluetooth)
}

/// `n` captures, newest first: every fifth unreadable, one with both sites' uploads, one with
/// the longest size, the rest never uploaded.
pub fn capture_rows(n: usize) -> Vec<wartui_app::capture::CaptureRow> {
    use wartui_app::capture::{CaptureRow, Uploads, started};
    use wartui_core::store::UploadRecord;
    let record =
        |job: &str| UploadRecord { jobs: job.to_owned(), uploaded_at_ms: EPOCH_MS, rows: 9 };
    (0..n)
        .map(|i| {
            let uploads = match i % 5 {
                4 => Uploads::Unreadable,
                1 => Uploads::Read {
                    wdgwars: Some(record("123456")),
                    wigle: Some(record("w-1")),
                    test_data: false,
                },
                _ => Uploads::Read { wdgwars: None, wigle: None, test_data: false },
            };
            let path = std::path::PathBuf::from(format!(
                "/root/loot/wartui/wartui-2026-12-{:02}-14-30-07.db",
                1 + i % 28
            ));
            CaptureRow {
                started: started(&path).expect("a dated name"),
                path,
                bytes: if i == 2 { u64::MAX } else { 12_300_000 + i as u64 * 1_000 },
                uploads,
                exports: Vec::new(),
            }
        })
        .collect()
}

/// A device as a scan heard it, under a synthetic address.
pub fn heard() -> Advertiser {
    Advertiser {
        octets: [0x9D, 0x6C],
        name: Some("wartui-9D6C".to_owned()),
        address: "02:00:5E:10:9D:6C".to_owned(),
    }
}

/// A pairing the device keeps, `already` held or just made.
pub fn paired(already: bool) -> Paired {
    Paired { found: heard(), status: BluetoothStatus::default(), already }
}

/// Every step of a pairing.
pub fn every_pair_step() -> Vec<PairStep> {
    vec![
        PairStep::Removing(heard()),
        PairStep::NoneHeld(heard()),
        PairStep::Checking(heard()),
        PairStep::Waiting,
        PairStep::Fault("updating the radio to the bundled image (40%)".to_owned()),
        PairStep::Forgotten,
        PairStep::Pairing(heard()),
        PairStep::NotReached(heard()),
    ]
}

/// Every way a pairing fails, with the texts a Pager's own stack gives.
pub fn every_pair_failure() -> Vec<PairFailure> {
    let found = heard;
    let several = TransportError::SeveralAdvertising { bridges: "9D:6C, 44:C0".to_owned() };
    let core = BridgeCore {
        mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x6C],
        image: None,
        version: BRIDGE_VERSION,
        trial: Trial::Settled,
        uptime_ms: 1_000,
        standing: Standing::OtherBuild,
    };
    let unproved = |error| PairFailure::Unproved { found: found(), held: true, error };
    vec![
        PairFailure::NotFound(TransportError::NotFound { bridge: None, secs: 12 }),
        PairFailure::NotFound(TransportError::NotFound {
            bridge: Some("9D:6C".to_owned()),
            secs: 12,
        }),
        PairFailure::NotFound(several),
        PairFailure::NotFound(TransportError::Bluetooth("the adapter stopped".to_owned())),
        PairFailure::NotFound(TransportError::NoAdapter),
        PairFailure::NotListed(found()),
        PairFailure::Unavailable("the adapter stopped".to_owned()),
        PairFailure::Stack("the pairings could not be saved".to_owned()),
        PairFailure::CouldNotPair { found: found(), why: "the link dropped".to_owned() },
        PairFailure::NotKept { found: found(), refusal: Refusal::Unbonded },
        PairFailure::NotKept { found: found(), refusal: Refusal::Rejected("refused".to_owned()) },
        PairFailure::Unserved { found: found(), dropped: true },
        PairFailure::Unserved { found: found(), dropped: false },
        unproved(LinkError::Closed),
        unproved(LinkError::Down("gone".to_owned())),
        unproved(LinkError::Incompatible(core)),
    ]
}

/// Where [`drive`] ends: open water off the coast at 50° N 30° W, a made-up place.
pub const DRIVE_END: wartui_core::trail::TrailPoint =
    wartui_core::trail::TrailPoint { lat: 50.06, lon: -29.94 };

/// A drive of `segments` segments of three points each, about 70 m apart, winding east and north
/// and ending at [`DRIVE_END`], every heat in turn, ten segments each. Each segment starts where the
/// last ended.
pub fn drive(segments: usize) -> Vec<wartui_core::trail::TrailSegment> {
    use wartui_core::trail::{Heat, TrailPoint, TrailSegment};
    const HEATS: [Heat; 5] = [Heat::Zero, Heat::Few, Heat::Several, Heat::Many, Heat::Dense];
    let steps = segments * 2;
    // About 70 m a step at 50° N, turning slowly so the line bends.
    let point = |step: usize| {
        let back = (steps - step) as f64;
        // Zero at the end, so the drive ends on `DRIVE_END`.
        let bend = (back / 9.0).sin();
        TrailPoint {
            lat: DRIVE_END.lat - back * 0.000_45 + bend * 0.002,
            lon: DRIVE_END.lon - back * 0.000_7,
        }
    };
    (0..segments)
        .map(|n| TrailSegment {
            seq: u32::try_from(n + 1).unwrap_or(u32::MAX),
            points: (2 * n..=2 * n + 2).map(point).collect(),
            heard_aps: u32::try_from(n).unwrap_or(0),
            heat: HEATS[(n / 10) % HEATS.len()],
            started_ms: EPOCH_MS + 1_000 * n as i64,
            ended_ms: EPOCH_MS + 1_000 * n as i64 + 900,
            joins_previous: n > 0,
        })
        .collect()
}

/// A parked capture: `segments` joined segments whose points all fall within 3 m of
/// [`DRIVE_END`], each heard by a few networks.
pub fn parked(segments: usize) -> Vec<wartui_core::trail::TrailSegment> {
    use wartui_core::trail::{Heat, TrailPoint, TrailSegment};
    // About a meter a step, wandering in a 2 m box.
    let point = |n: usize| TrailPoint {
        lat: DRIVE_END.lat + 0.000_01 * (n % 3) as f64,
        lon: DRIVE_END.lon + 0.000_01 * (n % 2) as f64,
    };
    (0..segments)
        .map(|n| TrailSegment {
            seq: u32::try_from(n + 1).unwrap_or(u32::MAX),
            points: (2 * n..=2 * n + 2).map(point).collect(),
            heard_aps: 12,
            heat: Heat::Several,
            started_ms: EPOCH_MS + 30_000 * n as i64,
            ended_ms: EPOCH_MS + 30_000 * n as i64 + 29_000,
            joins_previous: n > 0,
        })
        .collect()
}

/// The synthetic WDGWars gangs' ids and colors.
pub const GANGS: [(u32, u32); 3] = [(1, 0xE6_194B), (2, 0x3C_B44B), (3, 0x43_63D8)];

/// The synthetic territories' grid step, the site's: 0.02°, in micro-degrees.
pub const TERRITORY_STEP: i32 = 20_000;

/// When the synthetic territories were fetched, in Unix seconds.
pub const TERRITORIES_FETCHED: i64 = 1_767_225_600;

/// The synthetic territories' tiles: 49° to 52° N, 32° to 28° W, around [`DRIVE_END`].
pub fn territory_region() -> wartui_core::territory::Region {
    wartui_core::territory::Region::new(49, -32, 52, -28).expect("a region")
}

/// The synthetic cells: blocks of each gang around [`DRIVE_END`], 24 rows of 40, with gaps.
pub fn territory_cells() -> Vec<(i32, i32, u32)> {
    let (lat0, lng0) = (50_060_000, -29_940_000);
    let mut cells = Vec::new();
    for row in -12_i32..12 {
        for col in -20_i32..20 {
            let gang = match (row.div_euclid(4) * 7 + col.div_euclid(5) * 3).rem_euclid(5) {
                2 => 1,
                3 => 2,
                4 => 3,
                _ => continue,
            };
            cells.push((lat0 + row * TERRITORY_STEP, lng0 + col * TERRITORY_STEP, gang));
        }
    }
    cells
}

/// Every cell of the tiles from 49° to 51° N and 32° to 29° W, the first gang's: more than a read
/// at zoom 9 around [`DRIVE_END`] may hold.
pub fn dense_cells() -> Vec<(i32, i32, u32)> {
    let per = 1_000_000 / TERRITORY_STEP;
    (0..2 * per)
        .flat_map(|row| (0..3 * per).map(move |col| (row, col)))
        .map(|(row, col)| {
            (49_000_000 + row * TERRITORY_STEP, -32_000_000 + col * TERRITORY_STEP, 1)
        })
        .collect()
}

/// A territory cache at `path` holding `cells`, `(lat, lng, gang)` in micro-degrees, over
/// [`territory_region`], every tile fetched at `fetched_at`.
pub fn write_territories(path: &std::path::Path, cells: &[(i32, i32, u32)], fetched_at: i64) {
    use wartui_core::territory::{Cell, Color, Gang, Grid, Territories};
    let mut writer = Territories::open(path).expect("the cache opens");
    let mut import = writer.import(territory_region()).expect("an import");
    for (id, rgb) in GANGS {
        let color = Color::from_hex(&format!("#{rgb:06x}")).expect("a color");
        let gang = Gang { id, name: format!("Gang {id}"), color, logo: None };
        import.gang(&gang).expect("a gang");
    }
    for &(lat, lng, gang) in cells {
        let cell = Cell { lat, lng, gang, count: 3, users: 2, user_id: 7, relay: 1, towers: 0 };
        assert!(import.cell(&cell).expect("a cell"), "the region owns it");
    }
    let grid = Grid {
        through: "2026-01-01 00:00:00".to_owned(),
        fetched_at,
        lat_step: TERRITORY_STEP,
        lng_step: TERRITORY_STEP,
    };
    import.finish(&grid).expect("the import commits");
}

/// The territories overlay on a Map that shows them, its first read of the cache at `path` done
/// for `camera`.
pub fn overlay_read(
    path: &std::path::Path,
    camera: &wartui_pager::map::Camera,
) -> wartui_pager::territory::Overlay {
    use wartui_pager::territory::{Overlay, read};
    let mut overlay = Overlay::new();
    overlay.open(true);
    let ask = overlay.camera(camera, Instant::now()).expect("a read");
    overlay.read(read(path, &ask));
    overlay
}

/// The room the Map's bottom line has, in pixels: between the scale bar's plate, which ends by
/// 109 px at its longest, and the zoom ticks' plate, which starts at 438, less a 4 px gap each side
/// and the line's own plate margins.
pub const BOTTOM_LINE_ROOM: i32 = (438 - 4) - (109 + 4) - 6;
