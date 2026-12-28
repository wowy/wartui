//! What a front end shows of a capture: one [`View`], derived from a [`Snapshot`] by
//! [`View::of`], so a phone and the terminal show the same capture by the same rules. Which faults
//! a capture has and in what order, what state each node is in, what the planner and the receiver
//! are doing: each is decided here once, and a front end only words, colors and lays it out.
//!
//! **Plain data.** A `Snapshot` cannot cross a phone binding: it carries instants, byte arrays,
//! bit sets and protocol newtypes. Every field here is a `bool`, an integer, an `f64`, a `String`,
//! an `Option` or `Vec` of these, a type of this module, one of eighteen plain enums:
//! [`ChannelPool`], [`ResetCause`], [`Board`], [`PositionSource`], [`Constellation`], [`Planner`],
//! [`SdState`], [`SdLogState`], [`SdSpeed`], [`PowerOutcome`], [`SdFormatOutcome`], [`Standing`],
//! [`End`], [`FeedLoss`], [`PairingShown`], [`SourceKind`], [`SourceRadio`] and [`SourceState`],
//! a firmware [`Version`], three `u8`s, or a [`SourceId`], one `u32`.
//! Milliseconds are `i64`, the engine's `u64` totals stay `u64`, and counts of nodes are `u32`.
//!
//! **Data, never sentences.** A `String` here holds a datum: an address, a slot's label, a port, a
//! version, or the transport's own account of a failure. The words an operator reads are each
//! front end's.
//!
//! **A source carries no name.** A [`SourceRow`] holds its kind and radio, never what the source
//! calls itself, which can be an interface or a platform's API: a front end names it as the
//! operator knows it, "phone Wi-Fi" (`docs/sources.md`).
//!
//! **Pure.** [`View::of`] reads no clock and does no I/O: everything time-dependent comes from
//! [`Snapshot::now_ms`].

mod faults;
mod nodes;
mod receiver;
mod settings;

use wartui_bridge::BridgeInfo;
use wartui_core::engine::{Snapshot, SourceView};
use wartui_core::feed::FeedLoss;
#[cfg(doc)]
use wartui_core::nmea::Constellation;
use wartui_core::position::PositionSource;
use wartui_core::record::{HostLink, SourceId, SourceKind, SourceRadio};
use wartui_core::source::SourceState;
#[cfg(doc)]
use wartui_proto::bus::Board;
#[cfg(doc)]
use wartui_proto::bus::Version;
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::PairWindow;
#[cfg(doc)]
use wartui_proto::link::{End, PowerOutcome, SdFormatOutcome, SdLogState, SdState, Standing};
use wartui_proto::mac;
#[cfg(doc)]
use wartui_proto::plan::Planner;
use wartui_proto::plan::{ChannelPool, SCAN_CHANNELS};
#[cfg(doc)]
use wartui_proto::reset::ResetCause;

pub use faults::{Fault, LinkFault, LinkFaultKind, Note, OWED_FAULT_AFTER_MS, RejectsFrom};
pub use nodes::{
    FirmwareShown, NodeRow, NodeStatus, PowerCycle, Severity, ShareShown, SlotShown,
    channel_numbers, listed_channels,
};
pub use receiver::{
    Augmentation, FixShown, RATE_SHORT_FOR_MS, RateShown, ReceiverPort, ReceiverStatus,
    ReceiverSummary, ReceiverView, SatelliteShown, SkyDate, SkyView, receiver_rate,
};
pub use settings::{
    Answers, PlannerShown, PowerAnswered, SdAnswered, SdLogShown, SdShown, SettingsShown,
};
pub use wartui_proto::sd::SdSpeed;

/// Everything a front end's fleet view shows of one snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Unix milliseconds the snapshot was taken.
    pub now_ms: i64,
    /// Unix milliseconds the session began.
    pub started_at_ms: i64,
    /// The run was started with Bluetooth. [`FleetView::scan`] is what the planner does now, which
    /// is Wi-Fi alone while a host source has the Bluetooth.
    pub scans_bluetooth: bool,
    /// The host link and its state.
    pub link: LinkView,
    /// The bridge, once it has announced itself.
    pub bridge: Option<BridgeView>,
    /// The carrier's lid fan as the bridge last reported it.
    pub fan: Option<FanShown>,
    /// The carrier's slots: 6, 10 or 14, and 0 with no carrier or before the bridge announces.
    pub slots: u8,
    /// What the bridge's latest `Status` says of its Bluetooth host link and its own chips, by
    /// the fan's rule: `None` with the link down and before the first `Status`.
    pub bridge_status: Option<BridgeStatusShown>,
    /// What the bridge's planner is doing.
    pub fleet: FleetView,
    /// Every node, in the snapshot's order.
    pub nodes: Vec<NodeRow>,
    /// The capture's running totals.
    pub totals: Totals,
    /// Wi-Fi sightings per channel of the bridge's pool, in scan-table order.
    pub chart: Vec<ChannelBar>,
    /// Whether the rows have a position, and where it comes from.
    pub position: PositionView,
    /// The GPS receiver the view reports on, when one is read.
    pub receiver: Option<ReceiverView>,
    /// The platform's location feed, when the position chain has one.
    pub platform: Option<PlatformView>,
    /// What the operator should know that is no fault, in the order a front end lists them.
    pub notes: Vec<Note>,
    /// Every fault so far, most urgent first.
    pub faults: Vec<Fault>,
    /// The run holds its scan for a GPS fix.
    pub awaiting_fix: bool,
    /// The settings in force, as a settings screen seeds its rows.
    pub settings: SettingsShown,
    /// The bridge's latest answers to a power-cycle and a format.
    pub answers: Answers,
    /// The host's own battery and temperature, from its latest health reading.
    pub host: HostView,
    /// The receivers on the host beside the fleet, in the snapshot's order. Empty when only the
    /// fleet scans.
    pub sources: Vec<SourceRow>,
}

impl View {
    /// What a front end shows of `snapshot`, for a run that reaches its bridge over `over`, or has
    /// no device.
    #[must_use]
    pub fn of(snapshot: &Snapshot, over: impl Into<HostLink>) -> Self {
        let over = over.into();
        let nodes: Vec<NodeRow> =
            snapshot.nodes.iter().map(|node| NodeRow::of(snapshot, node)).collect();
        let (notes, faults) = faults::of(snapshot, &nodes);
        Self {
            now_ms: snapshot.now_ms,
            started_at_ms: snapshot.started_at_ms,
            scans_bluetooth: snapshot.scans_bluetooth,
            link: LinkView { up: snapshot.link_up, host: host(snapshot, over) },
            bridge: snapshot.bridge.as_ref().map(BridgeView::of),
            fan: fan(snapshot),
            slots: snapshot.node_board().slot_count(),
            bridge_status: bridge_status(snapshot),
            fleet: FleetView {
                pool: snapshot.pool,
                scan: scan(snapshot),
                planning: planning(snapshot, over),
            },
            nodes,
            totals: totals(snapshot),
            chart: chart(snapshot),
            position: PositionView::of(snapshot),
            receiver: snapshot.gps.as_ref().map(|gps| receiver::of(snapshot, gps)),
            platform: snapshot.platform.map(|platform| PlatformView {
                fresh: platform.fresh,
                last_fix_ms: platform.last_fix_ms,
                accuracy_m: platform.accuracy_m,
                loss: platform.loss,
            }),
            notes,
            faults,
            awaiting_fix: snapshot.awaiting_fix,
            settings: settings::of(snapshot),
            answers: settings::answers(snapshot),
            host: HostView {
                battery_pct: snapshot.host.battery_pct,
                temp_mc: snapshot.host.soc_temp_mc,
            },
            sources: snapshot.sources.iter().map(SourceRow::of).collect(),
        }
    }
}

/// A receiver on the host beside the fleet: what it is, what it is doing and what it counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceRow {
    /// Its row key.
    pub id: SourceId,
    /// Who it is.
    pub kind: SourceKind,
    /// What it hears with.
    pub radio: SourceRadio,
    /// What it is doing.
    pub state: SourceState,
    /// Sightings recorded.
    pub recorded: u64,
    /// Sightings lost on the way: dropped by a full feed, or refused as too old.
    pub lost: u64,
    /// It has the run's Bluetooth, for the whole run, so the fleet scans Wi-Fi alone.
    pub has_bluetooth: bool,
}

impl SourceRow {
    /// What a front end shows of `source`.
    #[must_use]
    pub const fn of(source: &SourceView) -> Self {
        Self {
            id: source.id,
            kind: source.kind,
            radio: source.radio,
            state: source.state,
            recorded: source.recorded,
            lost: source.dropped.saturating_add(source.refused),
            has_bluetooth: source.has_bluetooth,
        }
    }
}

/// The host's own battery and temperature. Each `None` where the host cannot read it, and before
/// its first reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostView {
    /// The battery's charge in percent, 0–100.
    pub battery_pct: Option<u8>,
    /// The host's temperature in thousandths of a degree Celsius.
    pub temp_mc: Option<i32>,
}

/// The host link and whether it is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkView {
    /// The link is up.
    pub up: bool,
    /// The host link the run uses, and what the bridge says of it.
    pub host: HostShown,
}

/// The host link the run uses, if any, and what the bridge's latest `Status` says of it while the
/// link is up: a stale one would describe a host that has gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostShown {
    /// Over USB. `bluetooth_waits`: a host the bridge would serve is connected to its C6.
    Usb {
        /// An encrypted, bonded central is connected to the C6, and waits while USB holds the
        /// bridge.
        bluetooth_waits: bool,
    },
    /// Over Bluetooth, with the link's MTU once the bridge has reported it.
    Bluetooth {
        /// The ATT MTU the bridge reports. `None` before it has.
        mtu: Option<u16>,
    },
    /// The run has no device. Its link is never up, which is no fault.
    None,
}

/// The bridge, as it announced itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeView {
    /// Its whole address.
    pub mac: String,
    /// The last two octets of its address, which tell boards apart.
    pub mac_tail: String,
    /// Its firmware version, `0.7.0`.
    pub firmware: String,
}

impl BridgeView {
    /// What a front end shows of the bridge `bridge` announced.
    #[must_use]
    pub fn of(bridge: &BridgeInfo) -> Self {
        Self {
            mac: mac::full(&bridge.mac).to_string(),
            mac_tail: mac::short(&bridge.mac).to_string(),
            firmware: bridge.fw_version.clone(),
        }
    }
}

/// The carrier's lid fan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanShown {
    /// The duty in force, in percent.
    pub duty_pct: u8,
    /// The speed over the last whole tach window. `None` before one.
    pub rpm: Option<u16>,
}

/// What the bridge's latest `Status` says of its Bluetooth host link and its own chips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeStatusShown {
    /// Bonds the bridge holds, `wartui_proto::bonds::MAX_BONDS` at most.
    pub bonds: u8,
    /// Whether a central that holds no bond may pair.
    pub pairing: PairingShown,
    /// Milliseconds since the bridge booted.
    pub uptime_ms: u32,
    /// The P4's die temperature in whole degrees Celsius, or `None` with no reading.
    pub die_temp_c: Option<i16>,
}

/// Whether a central that holds no bond may pair with the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingShown {
    /// Only a bonded central is served.
    Closed,
    /// A new central may pair for `secs` more seconds.
    Open {
        /// Seconds left, as of the bridge's report.
        secs: u16,
    },
    /// The bridge holds no bond, so it takes a new one at any time.
    UntilBonded,
}

impl From<PairWindow> for PairingShown {
    fn from(window: PairWindow) -> Self {
        match window {
            PairWindow::Closed => Self::Closed,
            PairWindow::Open { secs } => Self::Open { secs },
            PairWindow::UntilBonded => Self::UntilBonded,
        }
    }
}

/// What the bridge's planner is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetView {
    /// The channel pool the bridge reports. `None` before its first `Status`.
    pub pool: Option<ChannelPool>,
    /// What the planner is asked to scan.
    pub scan: ScanShown,
    /// How many nodes hold a share, or why none does.
    pub planning: Planning,
}

/// What the bridge's planner scans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanShown {
    /// The bridge has not reported yet, or the run has no device to.
    Unknown,
    /// Every node idles.
    Stopped,
    /// Every node sniffs Wi-Fi.
    Wifi,
    /// Wi-Fi, with Bluetooth asked for. `node`: the label of the slot given the Bluetooth scan, or
    /// `None` while no node holds it.
    WifiBluetooth {
        /// The label of the slot the bridge gave the Bluetooth scan.
        node: Option<String>,
    },
}

/// How many nodes hold a share of the bridge's plan, or why none does, first match first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Planning {
    /// The run has no device, so no node is awaited.
    NoDevice,
    /// `held` of the `of` nodes heard hold a share.
    Shares {
        /// Nodes holding a share.
        held: u32,
        /// Nodes heard.
        of: u32,
    },
    /// Nodes heartbeat, and none is assignable.
    NoneUsable {
        /// Nodes heartbeating.
        alive: u32,
    },
    /// No node heard yet.
    WaitingForNodes,
    /// Nodes heard only on an older major or minor.
    NeedUpdate {
        /// How many.
        nodes: u32,
    },
    /// Nodes heard only on a newer major or minor: the host is the one to update.
    HostBehind {
        /// How many.
        nodes: u32,
    },
    /// Nodes heard on older and on newer majors or minors.
    Undrivable {
        /// How many, both kinds together.
        nodes: u32,
    },
    /// Every node heard has stopped heartbeating.
    AllSilent,
}

/// The capture's running totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    /// Node records the bridge forwarded.
    pub frames: u64,
    /// Wi-Fi and Bluetooth sightings recorded. Cells are counted apart.
    pub sightings: u64,
    /// Of them, Wi-Fi.
    pub wifi_sightings: u64,
    /// Of them, Bluetooth.
    pub bluetooth_sightings: u64,
    /// Cell sightings recorded. Not in [`Self::sightings`].
    pub cell_sightings: u64,
    /// Heartbeats.
    pub heartbeats: u64,
    /// Rows the store wrote.
    pub stored: u64,
    /// Sighting batches lost between the nodes and the host.
    pub batches_lost: u64,
    /// Sighting batches dropped as resends.
    pub duplicate_batches: u64,
    /// Distinct Wi-Fi access points, estimated.
    pub unique_wifi: u64,
    /// Distinct Wi-Fi access points by band, estimated.
    pub wifi_by_band: WifiBandTotals,
    /// Distinct Bluetooth advertisers, estimated.
    pub unique_bluetooth: u64,
    /// Distinct cells, estimated.
    pub unique_cells: u64,
}

/// What a stopped capture counted, for the screen a front end shows as it ends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureStats {
    /// Whole seconds from the capture's start to its end.
    pub elapsed_s: u64,
    /// Its totals.
    pub totals: Totals,
    /// It was started with Bluetooth. A front end leaves the Bluetooth figures out of one that was
    /// not, and shows a zero for one that heard nothing.
    pub scans_bluetooth: bool,
    /// The receivers on the host beside the fleet, in the snapshot's order, each in the state the
    /// capture's end found it in. Empty when only the fleet scanned.
    pub sources: Vec<SourceRow>,
}

impl CaptureStats {
    /// The stats of the capture `snapshot` is the last of.
    #[must_use]
    pub fn of(snapshot: &Snapshot) -> Self {
        let elapsed_ms = snapshot.now_ms.saturating_sub(snapshot.started_at_ms);
        Self {
            elapsed_s: u64::try_from(elapsed_ms / 1000).unwrap_or(0),
            totals: totals(snapshot),
            scans_bluetooth: snapshot.scans_bluetooth,
            sources: snapshot.sources.iter().map(SourceRow::of).collect(),
        }
    }
}

/// Approximate distinct Wi-Fi access points counted in each recognized band.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WifiBandTotals {
    /// 2.4 GHz.
    pub ghz2_4: u64,
    /// 5 GHz.
    pub ghz5: u64,
    /// 6 GHz.
    pub ghz6: u64,
}

/// One charted channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelBar {
    /// The channel number.
    pub channel: u8,
    /// Wi-Fi sightings on it.
    pub sightings: u64,
    /// A band starts at it.
    pub starts_band: bool,
    /// A channel worth labeling between the band starts where there is room. 1, 6 and 11 are the
    /// 2.4 GHz channels that do not overlap, and each 5 GHz guide starts an 80 MHz block. A band
    /// start is not a guide.
    pub guide: bool,
}

/// Whether the rows have a position, and where. The coordinates are `None` while they have none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionView {
    /// The rows carry a position.
    pub located: bool,
    /// Which kind of tier gave it.
    pub source: PositionSource,
    /// Latitude, in degrees.
    pub lat: Option<f64>,
    /// Longitude, in degrees.
    pub lon: Option<f64>,
    /// The fix's reported horizontal accuracy, in meters, when its source gives one.
    pub accuracy_m: Option<f64>,
    /// When the fix was taken, in Unix milliseconds. `None` for a typed-in position.
    pub fix_at_ms: Option<i64>,
}

impl PositionView {
    fn of(snapshot: &Snapshot) -> Self {
        let fix = snapshot.position;
        let located = fix.is_located();
        Self {
            located,
            source: fix.source,
            lat: fix.lat.filter(|_| located),
            lon: fix.lon.filter(|_| located),
            accuracy_m: fix.accuracy.filter(|_| located),
            fix_at_ms: fix.at_ms.filter(|_| located),
        }
    }
}

/// The platform's location feed, for a phone to report on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlatformView {
    /// The feed holds a fix run: its fixes are arriving.
    pub fresh: bool,
    /// When the held fix was taken, in Unix milliseconds, if one is held.
    pub last_fix_ms: Option<i64>,
    /// The held fix's reported accuracy, in meters.
    pub accuracy_m: Option<f64>,
    /// Why fixes stopped, until the next one is taken.
    pub loss: Option<FeedLoss>,
}

/// The host link, reading the bridge's connected central only while the link is up.
fn host(snapshot: &Snapshot, over: HostLink) -> HostShown {
    let central = snapshot
        .bridge_status
        .filter(|_| snapshot.link_up)
        .and_then(|status| status.bluetooth.central);
    match over {
        HostLink::Usb => HostShown::Usb {
            bluetooth_waits: central.is_some_and(|central| central.encrypted && central.bonded),
        },
        HostLink::Bluetooth => HostShown::Bluetooth { mtu: central.map(|central| central.mtu) },
        HostLink::None => HostShown::None,
    }
}

/// The fan, or `None` with the link down, when the report is stale, before the bridge's first
/// `Status`, and with no carrier.
fn fan(snapshot: &Snapshot) -> Option<FanShown> {
    if !snapshot.link_up {
        return None;
    }
    let fan = snapshot.bridge_status?.fan?;
    Some(FanShown { duty_pct: fan.duty.get(), rpm: fan.rpm })
}

/// The bridge's latest `Status`, by [`fan`]'s rule: `None` with the link down and before the
/// first.
fn bridge_status(snapshot: &Snapshot) -> Option<BridgeStatusShown> {
    if !snapshot.link_up {
        return None;
    }
    let status = snapshot.bridge_status?;
    Some(BridgeStatusShown {
        bonds: status.bluetooth.bonds,
        pairing: status.bluetooth.window.into(),
        uptime_ms: status.uptime_ms,
        die_temp_c: status.health.p4_die_temp.c(),
    })
}

/// What the planner scans, naming the Bluetooth node by its slot's label on the announced board.
fn scan(snapshot: &Snapshot) -> ScanShown {
    match snapshot.scan {
        None => ScanShown::Unknown,
        Some(ScanMode::Stopped) => ScanShown::Stopped,
        Some(ScanMode::Wifi) => ScanShown::Wifi,
        Some(ScanMode::WifiBluetooth) => ScanShown::WifiBluetooth {
            node: snapshot.ble_slot.map(|slot| snapshot.node_board().label(slot).to_string()),
        },
    }
}

/// A count of nodes, as the view carries it.
fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// No device to plan for; else shares held; else nodes alive and none assignable; else no node
/// heard; else nodes on another major or minor; else silence.
fn planning(snapshot: &Snapshot, over: HostLink) -> Planning {
    if over == HostLink::None {
        return Planning::NoDevice;
    }
    let held = snapshot.nodes.iter().filter(|node| node.share.is_some()).count();
    if held > 0 {
        return Planning::Shares { held: count(held), of: count(snapshot.nodes.len()) };
    }
    if snapshot.alive > 0 {
        return Planning::NoneUsable { alive: count(snapshot.alive) };
    }
    if snapshot.nodes.is_empty() {
        return Planning::WaitingForNodes;
    }
    match (snapshot.needs_update, snapshot.host_behind) {
        (0, 0) => Planning::AllSilent,
        (older, 0) => Planning::NeedUpdate { nodes: count(older) },
        (0, newer) => Planning::HostBehind { nodes: count(newer) },
        (older, newer) => Planning::Undrivable { nodes: count(older + newer) },
    }
}

fn totals(snapshot: &Snapshot) -> Totals {
    let c = &snapshot.counters;
    Totals {
        frames: c.frames,
        sightings: c.observations,
        wifi_sightings: c.wifi_observations,
        bluetooth_sightings: c.ble_observations,
        cell_sightings: c.cell_observations,
        heartbeats: c.heartbeats,
        stored: snapshot.store.written,
        batches_lost: c.batches_lost,
        duplicate_batches: c.duplicate_batches,
        unique_wifi: snapshot.unique_wifi_aps,
        wifi_by_band: WifiBandTotals {
            ghz2_4: snapshot.unique_wifi_aps_by_band.ghz2_4,
            ghz5: snapshot.unique_wifi_aps_by_band.ghz5,
            ghz6: snapshot.unique_wifi_aps_by_band.ghz6,
        },
        unique_bluetooth: snapshot.unique_ble_aps,
        unique_cells: snapshot.unique_cells,
    }
}

/// A count in at most six characters: as it is below 10,000, then three significant figures with a
/// unit, `12.3k`, `506k`, `2.35M`, up to `18.4E`. The unique counts are estimates with about 0.4%
/// standard error ([`wartui_core::distinct`]), so later digits are noise.
#[must_use]
pub fn approx(n: u64) -> String {
    if n < 10_000 {
        return n.to_string();
    }
    let mut value = n as f64;
    for unit in ["k", "M", "G", "T", "P", "E"] {
        value /= 1e3;
        // Each step is judged on the figure as it would be printed, not the raw count, so one
        // that rounds up past its range (99,950 to "100.0k") moves on to the next.
        for (digits, below) in [(2, 10.0), (1, 100.0), (0, 1000.0)] {
            let text = format!("{value:.digits$}");
            if text.parse::<f64>().is_ok_and(|shown| shown < below) {
                return format!("{text}{unit}");
            }
        }
    }
    format!("{value:.0}E")
}

/// The channels each band starts at: 2.4 GHz, then the three 5 GHz runs the table holds.
const BAND_STARTS: [u8; 4] = [1, 36, 100, 149];

/// The channels a chart labels between the band starts where it has room: [`ChannelBar::guide`].
const GUIDES: [u8; 6] = [6, 11, 52, 116, 132, 165];

/// One bar per channel of the bridge's pool, in table order, or of `All` before the bridge reports
/// one: the pool a bridge with nothing stored holds. A channel outside the pool has no bar,
/// whatever it counts, and channel 14 is in no pool.
fn chart(snapshot: &Snapshot) -> Vec<ChannelBar> {
    let pool = snapshot.pool.unwrap_or(ChannelPool::All);
    (0u8..)
        .zip(SCAN_CHANNELS.iter().zip(&snapshot.wifi_by_channel))
        .filter(|&(i, _)| pool.contains(i))
        .map(|(_, (&channel, &sightings))| ChannelBar {
            channel,
            sightings,
            starts_band: BAND_STARTS.contains(&channel),
            guide: GUIDES.contains(&channel),
        })
        .collect()
}
