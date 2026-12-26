use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::civil::{date, time};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::sync::mpsc;
use wartui_app::session::Controls;
use wartui_app::settings::{Settings, SettingsStore};
use wartui_app::view::View;
use wartui_bridge::BridgeInfo;
use wartui_bridge::remember::BridgeMemory;
use wartui_core::engine::{
    BridgeStatus, Command, Counters, NodeState, NodeView, Now, Snapshot, SourceView, StoreStats,
    TailEntry,
};
use wartui_core::gps::{GpsCounters, GpsStatus, GpsView};
use wartui_core::nmea::{Constellation, FixMode, Satellite, Sky};
use wartui_core::position::{Fix, PositionSource};
use wartui_core::record::{SourceId, SourceKind, SourceRadio};
use wartui_core::source::SourceState;
use wartui_desktop::config::ConfigFile;
use wartui_proto::bus::{
    Board, Capabilities, MAX_SLOTS, NODE_VERSION, NodeBoard, RecordKind, Security, Slot, Version,
};
use wartui_proto::fleet::{ScanMode, Share};
use wartui_proto::link::{
    BluetoothStatus, HostOwner, LoopPhase, SdLog, SdLogState, SdState, SdStatus,
};
use wartui_proto::plan::{ChannelPool, ChannelSet, IndexRun, NUM_SCAN_CHANNELS, PlanSettings};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::SdSpeed;

use super::draw;
use super::ui::Ui;
use crate::config::{Config, Link};

/// The `wartui.toml` at `path`, as the view's store.
pub(super) fn file_store(path: &Path) -> Option<Arc<dyn SettingsStore>> {
    Some(Arc::new(ConfigFile::at(path.to_path_buf())))
}

/// Settings saved to the `wartui.toml` at `path`, last loaded as `saved`.
pub(super) fn saving(path: &Path, saved: Config) -> Settings {
    Settings::new(file_store(path), saved, BridgeMemory::default())
}

/// Settings saved to the `wartui.toml` at `path`, which held nothing.
pub(super) fn saving_to(path: &Path) -> Settings {
    saving(path, Config::default())
}

/// The capture every fixture's view is of.
pub(super) const CAPTURE: &str = "wartui-2026-12-14-09-30-00.db";

/// A view steering a capture through `tx`, the test's end of whose queue it reads, saving through
/// `settings`.
pub(super) fn steering(tx: &mpsc::Sender<Command>, settings: Settings) -> Ui {
    Ui::new(Controls::new(tx.clone(), settings, Vec::new()), PathBuf::from(CAPTURE))
}

/// A view saving through `settings`, for a test that reads none of its commands. Its queue's other
/// end is gone, so a command it sends is refused as though the engine had stopped.
pub(super) fn idle_with(settings: Settings) -> Ui {
    let (tx, _rx) = mpsc::channel(1);
    steering(&tx, settings)
}

/// A view saving nowhere, for a test that reads none of its commands.
pub(super) fn idle() -> Ui {
    idle_with(Settings::default())
}

/// The fixtures' wall-clock start, in unix milliseconds.
pub(super) const EPOCH_MS: i64 = 1_777_642_477_000;

/// A heartbeating node with no assignment, ending in `last`, in the slot that byte names.
pub(super) fn node(last: u8, reboots: u32, assignable: bool) -> NodeView {
    let now = Now { mono: Instant::now(), unix_ms: EPOCH_MS };
    let slot = Slot::from_u8(last % MAX_SLOTS as u8).expect("a slot");
    let mut state = NodeState::new(slot, now);
    state.mac = Some([0x02, 0x00, 0x5E, 0x10, 0x57, last]);
    state.last_seen_ms = EPOCH_MS + 60_000;
    state.last_heartbeat = Some(now.mono);
    state.counter = Some(174);
    state.reboots = reboots;
    state.heartbeats = 12;
    state.observations = 340;
    // Heartbeating unless a test says otherwise. A node that has not heartbeated
    // cannot be assigned, so every assignment test would become a refusal test.
    state.capabilities = Some(Capabilities::here(Board::Esp32c5));
    NodeView {
        state,
        alive: true,
        on_bus: true,
        assignable,
        share: None,
        adopted: false,
        starting: false,
    }
}

/// Known only by sightings filed under its slot: no heartbeat yet.
pub(super) fn unannounced(last: u8) -> NodeView {
    let mut view = node(last, 0, false);
    view.state.mac = None;
    view.state.capabilities = None;
    view.state.last_heartbeat = None;
    view.alive = false;
    view
}

/// Heartbeating from firmware a minor version behind this build's: known by its
/// heartbeat prefix, never assignable, and never counted as alive.
pub(super) fn outdated(last: u8) -> NodeView {
    let mut view = node(last, 0, false);
    let caps = Capabilities::here(Board::Esp32c5);
    let version = wartui_bridge::sim::minor_behind(NODE_VERSION);
    view.state.capabilities = Some(Capabilities { version, ..caps });
    view.state.last_heartbeat = None;
    view.alive = false;
    view
}

/// Heartbeating from firmware a minor version ahead of this build's: the host is the one
/// to update, and the node is never assignable.
pub(super) fn ahead(last: u8) -> NodeView {
    let mut view = outdated(last);
    let minor = NODE_VERSION.minor.checked_add(1).expect("a minor after this one");
    let caps = view.state.capabilities.expect("outdated sets one");
    view.state.capabilities =
        Some(Capabilities { version: Version { minor, ..NODE_VERSION }, ..caps });
    view
}

/// Give `view` the share `channels` under `epoch`, or the Bluetooth scan when `channels` is
/// empty, not yet adopted.
pub(super) fn give(view: &mut NodeView, epoch: u8, channels: ChannelSet) {
    let slot = view.state.slot;
    view.share = Some(Share { slot, epoch, ble: channels.is_empty(), channels });
    view.adopted = false;
}

/// Set `held_epoch` to the epoch of `view`'s share, as the node's heartbeat would after
/// adopting it.
pub(super) fn adopt(view: &mut NodeView) {
    let share = view.share.expect("something to adopt");
    view.state.held_epoch = Some(share.epoch);
    view.adopted = true;
}

/// Given channels and adopted: fully settled.
pub(super) fn assigned(last: u8) -> NodeView {
    let mut view = node(last, 0, true);
    give(&mut view, 9, ChannelSet::from_run(IndexRun::new(0, 0)));
    adopt(&mut view);
    view
}

/// Given channels its heartbeat does not yet say it holds.
pub(super) fn pending(last: u8) -> NodeView {
    let mut view = node(last, 0, true);
    give(&mut view, 10, ChannelSet::from_run(IndexRun::new(14, 38)));
    view
}

/// A running capture: five nodes in every assignment state, a full stream, and some
/// faults.
pub(super) fn busy() -> Snapshot {
    Snapshot {
        bridge: Some(BridgeInfo {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
            fw_version: "0.1.0".to_owned(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 1_000,
            node_board: NodeBoard::Carrier14,
            radio: None,
            image: None,
            version: wartui_proto::link::BRIDGE_VERSION,
            trial: wartui_proto::link::Trial::Settled,
        }),
        incompatible: None,
        link_up: true,
        link_error: None,
        link_cause: None,
        // What a device with none stored reports.
        pool: Some(ChannelPool::All),
        // What a device with none stored reports.
        planner: Some(PlanSettings::DEFAULT),
        scan: Some(ScanMode::Wifi),
        // Started with Bluetooth, so its Bluetooth totals show.
        scans_bluetooth: true,
        ble_slot: None,
        wardrive_esp: Some(false),
        // What a device with none stored reports.
        sd_log: Some(true),
        // What a device with none stored reports.
        sd_speed: Some(SdSpeed::Mhz8),
        unreachable: ChannelSet::empty(),
        nodes: vec![
            assigned(0x84),
            unannounced(0x85),
            node(0x86, 2, true),
            pending(0x87),
            pending(0x88),
        ],
        alive: 4,
        assignable: 4,
        needs_update: 0,
        host_behind: 0,
        tail: (0..40)
            .map(|n| TailEntry {
                // Where `node(0x84)` sits: A7, `N7`.
                slot: Slot::new(0, 6).expect("A7"),
                rx_at_ms: EPOCH_MS + i64::from(n) * 1000,
                bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, n],
                ssid: if n % 3 == 0 { String::new() } else { format!("network {n}") },
                security: Security::Wpa2Psk,
                channel: if n % 5 == 0 { 0 } else { 6 },
                rssi: -60,
                kind: if n % 5 == 0 { RecordKind::Ble } else { RecordKind::Wifi },
            })
            .collect(),
        unique_wifi_aps: 32,
        unique_wifi_aps_by_band: Default::default(),
        unique_ble_aps: 8,
        unique_cells: 0,
        wifi_by_channel: {
            let mut by_channel = [0; NUM_SCAN_CHANNELS as usize];
            by_channel[0] = 280;
            by_channel[5] = 310;
            by_channel[10] = 50;
            by_channel
        },
        counters: Counters {
            frames: 900,
            observations: 800,
            wifi_observations: 640,
            ble_observations: 160,
            cell_observations: 0,
            heartbeats: 90,
            undecodable: 1,
            incompatible: 2,
            garbled: 5,
            batches_lost: 0,
            duplicate_batches: 0,
            wifi_refused: 0,
            ble_refused: 0,
        },
        sources: Vec::new(),
        store: StoreStats { written: 800, dropped: 7, ..StoreStats::default() },
        bridge_status: Some(BridgeStatus {
            rx_count: 900,
            dropped_tx: 1300,
            dropped_since_attach: 0,
            uptime_ms: 60_000,
            fan: None,
            // A "64 GB" card, formatted, and logging.
            sd: Some(SdStatus {
                log: SdLog {
                    on: true,
                    state: SdLogState::Writing,
                    file: Some(7),
                    written: 1_258_291,
                    ..SdLog::OFF
                },
                ..SdStatus::card(SdState::Ready, 60_350, Some(55_000))
            }),
            // What a device on USB with no Bluetooth host reports.
            bluetooth: BluetoothStatus { owner: HostOwner::Usb, ..BluetoothStatus::default() },
            health: Default::default(),
        }),
        started_at_ms: EPOCH_MS,
        now_ms: EPOCH_MS + 60_000,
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
        host: wartui_core::health::Health::default(),
        free_bytes: Some(58 << 30),
        stopping: None,
    }
}

/// [`busy`] behind a device on `board`.
pub(super) fn on_board(board: NodeBoard) -> Snapshot {
    let mut snapshot = busy();
    if let Some(bridge) = snapshot.bridge.as_mut() {
        bridge.node_board = board;
    }
    snapshot
}

/// [`busy`] on a 14-node carrier with `n` alive nodes, `N1` up, and no stream.
pub(super) fn fleet_of(n: u8) -> Snapshot {
    // Byte 0x7E is slot 0 (`MAX_SLOTS` divides 126), so the slots run in order from `N1`.
    let nodes: Vec<NodeView> = (0..n).map(|i| node(0x7E + i, 0, true)).collect();
    Snapshot {
        nodes,
        alive: usize::from(n),
        assignable: usize::from(n),
        tail: Vec::new(),
        ..on_board(NodeBoard::Carrier14)
    }
}

/// No device, no nodes, no position.
pub(super) fn empty() -> Snapshot {
    Snapshot {
        bridge: None,
        link_up: false,
        link_error: Some("no device found".to_owned()),
        nodes: Vec::new(),
        alive: 0,
        assignable: 0,
        needs_update: 0,
        host_behind: 0,
        tail: Vec::new(),
        unique_wifi_aps: 0,
        unique_ble_aps: 0,
        unique_cells: 0,
        wifi_by_channel: [0; NUM_SCAN_CHANNELS as usize],
        counters: Counters::default(),
        sources: Vec::new(),
        store: StoreStats::default(),
        bridge_status: None,
        wardrive_esp: None,
        sd_log: None,
        sd_speed: None,
        planner: None,
        position: Fix::none(),
        ..busy()
    }
}

/// [`busy`] with a receiver attached, in `status`.
pub(super) fn with_gps(
    status: GpsStatus,
    counters: GpsCounters,
    source: PositionSource,
) -> Snapshot {
    let mut snapshot = busy();
    snapshot.position.source = source;
    if source == PositionSource::Gps {
        snapshot.position.lat = Some(48.1173);
        snapshot.position.lon = Some(11.5167);
    }
    snapshot.gps = Some(GpsView {
        status,
        counters,
        last_fix_ms: Some(EPOCH_MS),
        settled: Some(("/dev/ttyACM1".to_owned(), 9600)),
        pinned_baud: false,
        sky: Sky::default(),
        heard_ms: Some(EPOCH_MS),
        max_age: Duration::from_secs(5),
        via_bridge: false,
        rate_hz: None,
        written_rate_hz: None,
        rate_below_since_ms: None,
    });
    snapshot
}

/// [`with_gps`] with a 3D DGPS fix, heard half a second ago, and `in_view` GPS satellites, the
/// first eight of them used.
pub(super) fn with_sky(in_view: u16) -> Snapshot {
    let mut snapshot = with_gps(
        GpsStatus::Fixed { satellites: Some(8) },
        GpsCounters { sentences: 1_234, fixes: 400, rejected: 0 },
        PositionSource::Gps,
    );
    let now_ms = snapshot.now_ms;
    let gps = snapshot.gps.as_mut().expect("a receiver");
    gps.heard_ms = Some(now_ms - 500);
    gps.sky = Sky {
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
                system: Constellation::Gps,
                prn,
                snr: u8::try_from(46_u16.saturating_sub(prn)).ok(),
                used: prn <= 8,
            })
            .collect(),
    };
    snapshot
}

/// [`with_gps`], for a receiver whose rate the operator set.
pub(super) fn with_pinned_gps(status: GpsStatus, counters: GpsCounters) -> Snapshot {
    let mut snapshot = with_gps(status, counters, PositionSource::Static);
    if let Some(gps) = snapshot.gps.as_mut() {
        gps.pinned_baud = true;
    }
    snapshot
}

/// [`with_sky`], read from the device's receiver rather than a host port.
pub(super) fn with_bridge_sky(in_view: u16) -> Snapshot {
    let mut snapshot = with_sky(in_view);
    if let Some(gps) = snapshot.gps.as_mut() {
        gps.via_bridge = true;
        gps.settled = None;
    }
    snapshot
}

/// A run holding its scan for a GPS fix: a receiver searching the sky, the device stopped.
pub(super) fn awaiting_fix() -> Snapshot {
    let mut snapshot = with_gps(
        GpsStatus::Searching,
        GpsCounters { sentences: 40, fixes: 0, rejected: 0 },
        PositionSource::None,
    );
    snapshot.scan = Some(ScanMode::Stopped);
    snapshot.awaiting_fix = true;
    let now_ms = snapshot.now_ms;
    if let Some(gps) = snapshot.gps.as_mut() {
        gps.heard_ms = Some(now_ms - 500);
    }
    snapshot
}

/// A host source of `kind` hearing with `radio`, in `state`, `recorded` its sightings. It calls
/// itself `wlan9`, which no screen shows.
pub(super) fn source(
    id: u32,
    (kind, radio): (SourceKind, SourceRadio),
    state: SourceState,
    recorded: u64,
) -> SourceView {
    SourceView {
        id: SourceId(id),
        kind,
        radio,
        name: "wlan9".to_owned(),
        state,
        recorded,
        deduplicated: 40,
        excluded: 0,
        dropped: 3,
        refused: 1,
        has_bluetooth: false,
    }
}

/// [`busy`] with two host sources beside the fleet: the phone's Wi-Fi recording, and its
/// Bluetooth not allowed.
pub(super) fn with_sources() -> Snapshot {
    let sources = vec![
        source(2, (SourceKind::Phone, SourceRadio::Wifi), SourceState::Running, 1_204),
        source(3, (SourceKind::Phone, SourceRadio::Bluetooth), SourceState::Refused, 0),
    ];
    Snapshot { sources, ..busy() }
}

/// What the view draws of `snapshot` for a run over USB, the link [`idle`]'s view uses.
pub(super) fn view(snapshot: &Snapshot) -> View {
    View::of(snapshot, Link::Usb)
}

/// `snapshot` drawn at 200×40, as text.
pub(super) fn rendered(snapshot: &Snapshot) -> String {
    let mut terminal = Terminal::new(TestBackend::new(200, 40)).expect("test backend");
    terminal.draw(|frame| draw(frame, snapshot, &mut idle())).expect("drawing");
    terminal.backend().to_string()
}
