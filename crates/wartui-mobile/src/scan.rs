//! The Scan tab: what the capture, or the watch before it, shows, as plain data.
//!
//! **Pure.** [`model`] builds it from the stage, the link, the `View`, the feed's state the view
//! carries and the phone's radios, and reads no clock, so a test states what a screen shows from a
//! snapshot.
//!
//! **Each scan type's Start is locked until its capture could run** ([`ScanModel::start_lock`]),
//! and the app refuses a Start it locks. With a device both read the same: a bridge announced, the
//! link up, the bridge readable past its frozen core, and a node ready. With none, a capture has
//! the phone's radios alone ([`PhoneRadios`]), so the two can differ, and
//! `session::missing_source` says what each lacks, as it does when the session starts. The lock
//! names the switches to turn on as the Settings tab labels them, and only those the phone has a
//! radio for: a switch it lacks unlocks nothing. While a device is being connected both are
//! locked, whatever the phone could scan: a capture without the device is the operator's choice,
//! made by canceling the connect. An excluded list that could not be read locks both ahead of any
//! other reason, since a capture would record the networks the operator excluded.
//!
//! **With no device nothing names a node or a link** ([`ScanModel::no_device`],
//! [`ScanModel::nodes_line`]), and none is marked ([`ScanModel::nodes`]). One line says the phone's
//! radios are all there is, before Start and for the whole capture, as a hint: it is what the
//! operator chose, not a fault. The headline is worded from the capture's sources, since no fleet
//! reports a scan.
//!
//! **A node's mark agrees with the nodes line** ([`NodeMark::tone`]): one is `Ok` exactly when the
//! line counts its node ok. Severity alone would draw a hot node that still scans as a warning
//! under a line that counts it ok, and a starting node as healthy under one that does not.

use wartui_app::session::{MissingSource, missing_source};
use wartui_app::view::{
    CaptureStats, ChannelBar, Fault, NodeRow, NodeStatus, SourceRow, Totals, View, WifiBandTotals,
};
use wartui_core::engine::StopReason;
use wartui_core::feed::FeedLoss;
use wartui_core::record::SourceRadio;
use wartui_core::store::StoreReport;

use crate::device::tile;
use crate::flow::Stage;
use crate::host::Host;
use crate::model::{LinkOver, TextLine, Tone};
use crate::settings::Units;
use crate::wording;
use crate::wording::settings as settings_words;
use crate::wording::update as update_words;

/// What the Scan tab shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanModel {
    /// The one line on top: `idle - 13 of 14 nodes ready`, `scan wifi + bt`.
    pub headline: TextLine,
    /// Where rows are placed: `pos (phone) ±4 m`, `pos (device), 9 sats`, `pos none`.
    pub position: TextLine,
    /// `position` as the capture's notification words it: `pos ±4 m`, `pos fix` for the phone's
    /// fix, which the phone's own notification need not name, and else `position`'s text.
    pub notice_position: String,
    /// The capture was started with Bluetooth, so its Bluetooth figures are shown, a zero included.
    /// It holds for the run, whoever scans the Bluetooth, and is `false` with no capture running.
    pub scans_bluetooth: bool,
    /// Seconds since the capture started, while one runs.
    pub elapsed_s: Option<u64>,
    /// Distinct Wi-Fi access points, estimated. The phone draws the `~`.
    pub unique_wifi: u64,
    /// Distinct Wi-Fi access points per band, estimated; an AP heard on several bands counts in
    /// each. The phone draws the `~`.
    pub unique_wifi_by_band: WifiBandTotals,
    /// Distinct Bluetooth advertisers, estimated.
    pub unique_bluetooth: u64,
    /// Wi-Fi sightings recorded.
    pub wifi_sightings: u64,
    /// Bluetooth sightings recorded.
    pub bluetooth_sightings: u64,
    /// The cell towers heard, zeros included. `None` when the run has no cell source.
    pub cells: Option<CellTotals>,
    /// Wi-Fi sightings per channel of the bridge's pool, in scan-table order.
    pub chart: Vec<ChannelBar>,
    /// Nodes alive and holding to the plan.
    pub nodes_ok: u32,
    /// Nodes heard.
    pub nodes_total: u32,
    /// `13 of 14 ok   N4 stale`. `None` with no device, which has no nodes to count.
    pub nodes_line: Option<TextLine>,
    /// The carrier's slots: 6, 10 or 14, and 0 with no carrier or no device.
    pub slots: u8,
    /// A mark per node present, in the view's order: `nodes_total` of them, `nodes_ok` of them
    /// toned `Ok`. A slot with no mark is an empty place. Empty with no device.
    pub nodes: Vec<NodeMark>,
    /// That only this phone's radios scan, before a capture with no device could start and for as
    /// long as one runs: `no device connected: this phone's radios only`. `None` with a device, and
    /// when no such capture could start.
    pub no_device: Option<TextLine>,
    /// Every fault, most urgent first, except why the link is down, which the header's line says.
    pub faults: Vec<TextLine>,
    /// What the operator should know that is no fault, in the view's order, except what the
    /// header's line says.
    pub notes: Vec<TextLine>,
    /// Each receiver on the phone beside the nodes, in the view's order: `phone Wi-Fi 1,204`, or
    /// why it records nothing. Empty when only the nodes scan.
    pub sources: Vec<TextLine>,
    /// The wait for a fix, while the capture holds its scan for one.
    pub fix_wait: Option<FixWaitModel>,
    /// The stopped capture, in `Summary`.
    pub summary: Option<SummaryModel>,
    /// Why each scan type's Start is locked, when it is.
    pub start_lock: StartLock,
    /// What the phone can offer when its location feed is lost.
    pub location_remedy: Option<LocationRemedy>,
}

/// A node on the Scan tab: where it sits and how it is doing, for a pip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeMark {
    /// Its place on the board, from 0: the silk number less one.
    pub tile: u8,
    /// `N4`.
    pub label: String,
    /// How it is doing, by the rule `nodes_line` counts by: `Ok` when it is counted in `nodes_ok`,
    /// a hot die or a supply drop included, and `Hint` when it is not counted yet and needs
    /// nothing.
    pub tone: Tone,
}

/// Why each scan type's Start is locked, `None` where a capture could start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartLock {
    /// A Wi-Fi scan's Start.
    pub wifi: Option<TextLine>,
    /// A Wi-Fi and Bluetooth scan's Start.
    pub wifi_bluetooth: Option<TextLine>,
}

impl StartLock {
    /// Both scan types locked, or not, for the same reason.
    fn both(why: Option<TextLine>) -> Self {
        Self { wifi: why.clone(), wifi_bluetooth: why }
    }

    /// The lock on a Start that scans Bluetooth beside Wi-Fi when `bluetooth`.
    pub(crate) fn of(self, bluetooth: bool) -> Option<TextLine> {
        if bluetooth { self.wifi_bluetooth } else { self.wifi }
    }
}

/// A radio of the phone's, as a capture's source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PhoneRadio {
    /// The phone has none.
    #[default]
    Absent,
    /// Its switch is off.
    Off,
    /// Its switch is on, so the next capture runs it.
    On,
}

impl PhoneRadio {
    /// The radio the phone `has`, or not, with its switch `on`, or not.
    pub(crate) const fn new(has: bool, on: bool) -> Self {
        match (has, on) {
            (false, _) => Self::Absent,
            (true, false) => Self::Off,
            (true, true) => Self::On,
        }
    }
}

/// The phone's radios, as the sources of a capture with no device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PhoneRadios {
    pub(crate) wifi: PhoneRadio,
    pub(crate) bluetooth: PhoneRadio,
    pub(crate) cell: PhoneRadio,
}

impl PhoneRadios {
    /// What a capture with no device lacks to start, scanning Bluetooth beside Wi-Fi when
    /// `bluetooth`: the session's own rule, over the radios switched on.
    pub(crate) fn missing(self, bluetooth: bool) -> Option<MissingSource> {
        let radios = [
            (SourceRadio::Wifi, self.wifi),
            (SourceRadio::Bluetooth, self.bluetooth),
            (SourceRadio::Cellular, self.cell),
        ];
        let on = radios.into_iter().filter(|(_, radio)| *radio == PhoneRadio::On);
        missing_source(on.map(|(radio, _)| radio), bluetooth)
    }

    /// Whether a capture with no device could start in some scan type.
    pub(crate) fn can_start(self) -> bool {
        [false, true].into_iter().any(|bluetooth| self.missing(bluetooth).is_none())
    }
}

/// The capture's wait for a fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixWaitModel {
    /// What it waits on.
    pub line: TextLine,
    /// Seconds waited.
    pub waited_s: u64,
}

/// A stopped capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryModel {
    /// The capture file's name.
    pub file: String,
    /// Rows written.
    pub written: u64,
    /// Rows lost, whether to a full write queue or a failed write.
    pub dropped: u64,
    /// Why the capture stopped itself, `None` when the operator stopped it.
    pub reason: Option<TextLine>,
    /// Whole seconds the capture ran.
    pub elapsed_s: u64,
    /// Distinct Wi-Fi access points, estimated. The phone draws the `~`.
    pub unique_wifi: u64,
    /// Distinct Wi-Fi access points per band, estimated; an AP heard on several bands counts in
    /// each. The phone draws the `~`.
    pub unique_wifi_by_band: WifiBandTotals,
    /// Wi-Fi sightings recorded.
    pub wifi_sightings: u64,
    /// What it heard over Bluetooth, zeros included. `None` when it was started on Wi-Fi alone.
    pub bluetooth: Option<BluetoothTotals>,
    /// The cell towers heard, zeros included. `None` when it ran with no cell source.
    pub cells: Option<CellTotals>,
    /// Each receiver on the phone beside the nodes, in the view's order. Empty when only the nodes
    /// scanned.
    pub sources: Vec<SourceTotal>,
}

impl SummaryModel {
    /// The summary of the capture in `file`, from what its session gave back as it ended.
    pub(crate) fn of(
        file: String,
        report: &StoreReport,
        reason: Option<StopReason>,
        stats: &CaptureStats,
    ) -> Self {
        let totals = stats.totals;
        Self {
            file,
            written: report.written,
            dropped: report.lost(),
            reason: reason
                .map(|reason| TextLine::new(wording::capture_stopped(reason), Tone::Warning)),
            elapsed_s: stats.elapsed_s,
            unique_wifi: totals.unique_wifi,
            unique_wifi_by_band: totals.wifi_by_band,
            wifi_sightings: totals.wifi_sightings,
            bluetooth: stats.scans_bluetooth.then_some(BluetoothTotals {
                unique: totals.unique_bluetooth,
                sightings: totals.bluetooth_sightings,
            }),
            cells: cells(&stats.sources, &totals),
            sources: stats
                .sources
                .iter()
                .map(|source| SourceTotal {
                    name: wording::source_name(source.kind, source.radio).to_owned(),
                    line: wording::source_total(source),
                })
                .collect(),
        }
    }
}

/// What a stopped capture heard over Bluetooth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BluetoothTotals {
    /// Distinct Bluetooth advertisers, estimated. The phone draws the `~`.
    pub unique: u64,
    /// Bluetooth sightings recorded.
    pub sightings: u64,
}

/// What a capture's cell source heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellTotals {
    /// Distinct cells, estimated. The phone draws the `~`.
    pub unique: u64,
    /// Cell sightings recorded.
    pub sightings: u64,
}

/// What a receiver on the phone recorded in a stopped capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceTotal {
    /// The receiver: `phone Wi-Fi`.
    pub name: String,
    /// What it recorded, and why no more when it was kept from scanning: `1,204 sightings`,
    /// `0 sightings, not allowed`.
    pub line: TextLine,
}

/// What a phone can offer the operator when its location feed is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationRemedy {
    /// Ask for the location permission again: it was refused.
    Grant,
    /// Ask for precise location: only approximate was allowed.
    Precise,
    /// Open the settings that turn location on: it is off.
    TurnOn,
}

/// What the Scan tab asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanIntent {
    /// Start a capture, scanning Bluetooth beside Wi-Fi when `bluetooth`. `utc_offset_s` is the
    /// phone's offset from UTC, which names the capture for its local second.
    Start {
        /// Scan Bluetooth beside Wi-Fi.
        bluetooth: bool,
        /// The phone's offset from UTC, in seconds.
        utc_offset_s: i32,
    },
    /// Start the scan without waiting for a fix.
    StartWithoutFix,
    /// Stop the capture.
    Stop,
    /// Put the summary away.
    DismissSummary,
}

/// The position line with no view yet.
const NO_POSITION: &str = "pos none";

/// The Scan tab at `stage`, over `over`, `None` with no device, from `view`, the watch's or the
/// capture's latest, and `summary`, the last capture stopped. `radios` is what a capture with no
/// device would scan with, and its lengths are in `units`. `excluded_unreadable` when the stored
/// excluded list could not be read.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub(crate) fn model(
    stage: Stage,
    over: Option<LinkOver>,
    view: Option<&View>,
    summary: Option<&SummaryModel>,
    radios: PhoneRadios,
    units: Units,
    host: Host,
    excluded_unreadable: bool,
) -> ScanModel {
    let (ok, others) = view.map(nodes).unwrap_or_default();
    let total = view.map_or(0, |view| count(view.nodes.len()));
    let elapsed_s = view.filter(|_| runs(stage)).map(elapsed);
    let totals = view.map(|view| view.totals).unwrap_or_default();
    // With no device there are no nodes to mark, as there are none to count.
    let fleet = view.filter(|_| over.is_some());
    ScanModel {
        headline: headline(stage, over, view, ok, total),
        position: view.map_or_else(
            || TextLine::new(NO_POSITION, Tone::Hint),
            |view| {
                let tone = if view.position.located { Tone::Ok } else { Tone::Warning };
                TextLine::new(wording::position(view, units, host), tone)
            },
        ),
        notice_position: view.map_or_else(
            || NO_POSITION.to_owned(),
            |view| wording::notice_position(view, units, host),
        ),
        scans_bluetooth: view.is_some_and(|view| view.scans_bluetooth),
        elapsed_s,
        unique_wifi: totals.unique_wifi,
        unique_wifi_by_band: totals.wifi_by_band,
        unique_bluetooth: totals.unique_bluetooth,
        wifi_sightings: totals.wifi_sightings,
        bluetooth_sightings: totals.bluetooth_sightings,
        cells: view.and_then(|view| cells(&view.sources, &totals)),
        chart: view.map(|view| view.chart.clone()).unwrap_or_default(),
        nodes_ok: ok,
        nodes_total: total,
        nodes_line: over.map(|_| {
            TextLine::new(
                wording::nodes_line(ok, total, &others),
                if others.is_empty() { Tone::Text } else { Tone::Warning },
            )
        }),
        slots: fleet.map_or(0, |view| view.slots),
        nodes: fleet.map_or_else(Vec::new, |view| {
            view.nodes.iter().map(|row| mark(row, view.slots)).collect()
        }),
        no_device: no_device(stage, over, radios),
        faults: view.map_or_else(Vec::new, |view| wording::faults(view, host)),
        notes: view.map_or_else(Vec::new, wording::notes),
        sources: view
            .map_or_else(Vec::new, |view| view.sources.iter().map(wording::source_line).collect()),
        fix_wait: view.filter(|_| stage == Stage::WaitingForFix).map(|view| FixWaitModel {
            line: TextLine::new(wording::fix_wait(view, host), Tone::Warning),
            waited_s: elapsed(view),
        }),
        summary: summary.filter(|_| stage == Stage::Summary).cloned(),
        start_lock: start_lock(stage, over, view, radios, excluded_unreadable),
        location_remedy: view.and_then(|view| view.platform).and_then(|p| p.loss).and_then(remedy),
    }
}

/// The cells of a run with `sources`, from its `totals`, or `None` when no source hears cells.
fn cells(sources: &[SourceRow], totals: &Totals) -> Option<CellTotals> {
    sources
        .iter()
        .any(|source| source.radio == SourceRadio::Cellular)
        .then_some(CellTotals { unique: totals.unique_cells, sightings: totals.cell_sightings })
}

/// That only the phone's radios scan, at `stage` over `over` with `radios` (the module's `//!`).
fn no_device(stage: Stage, over: Option<LinkOver>, radios: PhoneRadios) -> Option<TextLine> {
    if over.is_some() {
        return None;
    }
    let line = match stage {
        Stage::NoBridge | Stage::Summary => {
            radios.can_start().then_some(wording::PHONE_ONLY_READY)?
        }
        Stage::WaitingForFix | Stage::Scanning | Stage::Stopping => wording::PHONE_ONLY,
        // Each has a device, or is reaching for one.
        Stage::Connecting | Stage::Idle | Stage::Updating => return None,
    };
    Some(TextLine::new(line, Tone::Hint))
}

/// Why each scan type's Start is locked at `stage`, over `over` with `view` and `radios`, and first
/// whether it is for an excluded list that could not be read (`excluded_unreadable`).
#[must_use]
pub(crate) fn start_lock(
    stage: Stage,
    over: Option<LinkOver>,
    view: Option<&View>,
    radios: PhoneRadios,
    excluded_unreadable: bool,
) -> StartLock {
    let locked = |why: &str| StartLock::both(Some(TextLine::new(why, Tone::Warning)));
    if excluded_unreadable {
        return locked(settings_words::EXCLUDED_UNREADABLE);
    }
    let each = |why: &dyn Fn(bool) -> Option<String>| {
        let lock = |bluetooth| why(bluetooth).map(|why| TextLine::new(why, Tone::Warning));
        StartLock { wifi: lock(false), wifi_bluetooth: lock(true) }
    };
    match (stage, over) {
        (Stage::NoBridge, _) | (Stage::Summary, None) => each(&|bluetooth| {
            radios.missing(bluetooth).map(|missing| {
                let has = |radio| radio != PhoneRadio::Absent;
                let (wifi, cell) = (has(radios.wifi), has(radios.cell));
                // With no Bluetooth radio, no switch unlocks a scan that needs one.
                if bluetooth && !has(radios.bluetooth) {
                    wording::CONNECT_FIRST.to_owned()
                } else {
                    wording::turn_on_source(missing, wifi, cell)
                }
            })
        }),
        (Stage::Connecting, _) => each(&|bluetooth| {
            let why = match radios.missing(bluetooth) {
                None => wording::CANCEL_CONNECT_FIRST,
                Some(MissingSource::WifiOrCell | MissingSource::Bluetooth) => wording::NOT_ANSWERED,
            };
            Some(why.to_owned())
        }),
        (Stage::WaitingForFix | Stage::Scanning, _) => locked(wording::SCAN_RUNNING),
        (Stage::Stopping, _) => locked(wording::SCAN_STOPPING),
        (Stage::Updating, _) => locked(update_words::UPDATE_RUNNING),
        (Stage::Idle, _) | (Stage::Summary, Some(_)) => StartLock::both(device_lock(view)),
    }
}

/// Why no capture could start on the device `view` shows, or `None` when one could.
fn device_lock(view: Option<&View>) -> Option<TextLine> {
    let locked = |why: &str| Some(TextLine::new(why, Tone::Warning));
    let Some(view) = view else { return locked(wording::NOT_ANSWERED) };
    let incompatible = view.faults.iter().find_map(|fault| match fault {
        Fault::BridgeIncompatible { bridge, host, standing } => {
            Some(wording::incompatible(*bridge, *host, *standing))
        }
        _ => None,
    });
    if let Some(incompatible) = incompatible {
        return Some(TextLine::new(incompatible, Tone::Fault));
    }
    if view.bridge.is_none() {
        return locked(wording::NOT_ANSWERED);
    }
    if !view.link.up {
        return locked(wording::LINK_IS_DOWN);
    }
    if nodes(view).0 == 0 {
        return locked(wording::NO_NODE_READY);
    }
    None
}

/// What the phone can offer for `loss`, if anything.
const fn remedy(loss: FeedLoss) -> Option<LocationRemedy> {
    match loss {
        FeedLoss::Denied => Some(LocationRemedy::Grant),
        FeedLoss::Approximate => Some(LocationRemedy::Precise),
        FeedLoss::Disabled => Some(LocationRemedy::TurnOn),
        FeedLoss::Unavailable => None,
    }
}

/// Whether a capture runs at `stage`.
const fn runs(stage: Stage) -> bool {
    matches!(stage, Stage::WaitingForFix | Stage::Scanning | Stage::Stopping)
}

/// Seconds from the view's start to its snapshot.
fn elapsed(view: &View) -> u64 {
    u64::try_from((view.now_ms - view.started_at_ms) / 1000).unwrap_or(0)
}

/// The headline at `stage`, over `over`.
fn headline(
    stage: Stage,
    over: Option<LinkOver>,
    view: Option<&View>,
    ok: u32,
    total: u32,
) -> TextLine {
    match stage {
        // The last capture had no device, and there is none to be idle.
        Stage::Summary if over.is_none() => TextLine::new(wording::NO_BRIDGE, Tone::Hint),
        Stage::NoBridge => TextLine::new(wording::NO_BRIDGE, Tone::Hint),
        Stage::Connecting => TextLine::new(wording::CONNECTING, Tone::Hint),
        Stage::Idle | Stage::Summary => {
            let tone = if ok > 0 { Tone::Text } else { Tone::Warning };
            TextLine::new(wording::idle(ok, total), tone)
        }
        Stage::WaitingForFix => TextLine::new(wording::WAITING_FOR_FIX, Tone::Warning),
        Stage::Scanning => match view {
            Some(view) if over.is_none() => TextLine::new(
                wording::scan_with_phone(&view.sources, view.scans_bluetooth),
                Tone::Ok,
            ),
            Some(view) => {
                let sourced = view.sources.iter().any(|source| source.has_bluetooth);
                TextLine::new(wording::scan(&view.fleet.scan, sourced), Tone::Ok)
            }
            None => TextLine::new(wording::CONNECTING, Tone::Hint),
        },
        Stage::Stopping => TextLine::new(wording::SCAN_STOPPING, Tone::Hint),
        Stage::Updating => TextLine::new(update_words::UPDATE_RUNNING, Tone::Hint),
    }
}

/// How many nodes are ready, and every other node's name and status.
fn nodes(view: &View) -> (u32, Vec<(String, NodeStatus)>) {
    let ok = view.nodes.iter().filter(|node| ready(node.status)).count();
    let others = view
        .nodes
        .iter()
        .filter(|node| !ready(node.status))
        .map(|node| (node.name().to_owned(), node.status))
        .collect();
    (count(ok), others)
}

/// Whether a node of `status` counts as ready. A deaf node still scans, and hears its other
/// channels in full.
const fn ready(status: NodeStatus) -> bool {
    matches!(status, NodeStatus::Alive | NodeStatus::Rebooted { .. } | NodeStatus::Deaf { .. })
}

/// A node's mark, placed on a carrier of `slots` (the module's `//!`).
fn mark(row: &NodeRow, slots: u8) -> NodeMark {
    let tone = if ready(row.status) {
        Tone::Ok
    } else {
        match wording::severity_tone(row.severity) {
            Tone::Ok => Tone::Hint,
            tone => tone,
        }
    };
    NodeMark { tile: tile(row, slots), label: row.name().to_owned(), tone }
}

/// A count of nodes, as the model carries it.
fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use wartui_app::settings::Link;
    use wartui_app::view::{
        Augmentation, FixShown, Note, PositionView, ReceiverPort, ReceiverStatus, ReceiverSummary,
        ReceiverView, ScanShown, Severity,
    };
    use wartui_bridge::{BridgeInfo, DisconnectCause};
    use wartui_core::engine::{
        EngineConfig, FleetEngine, NodeState, NodeView, Now, PlatformView, Snapshot, StoreStats,
    };
    use wartui_core::gps::{GpsCounters, GpsStatus, GpsView};
    use wartui_core::nmea::Sky;
    use wartui_core::position::PositionSource;
    use wartui_core::record::{HostLink, SourceKind};
    use wartui_core::source::SourceInfo;
    use wartui_proto::bus::{
        Board, Capabilities, DieTemp, ListenChannel, NODE_VERSION, NodeBoard, Slot, Version,
    };
    use wartui_proto::link::{BRIDGE_VERSION, LoopPhase, Trial};
    use wartui_proto::plan::{ChannelSet, index_of};
    use wartui_proto::reset::ResetCause;

    use super::*;
    use crate::source::{PHONE_BLUETOOTH, PHONE_CELL, PHONE_WIFI};

    /// A snapshot of an announced bridge with the link up and no node heard.
    fn snapshot() -> Snapshot {
        let now = Now { mono: Instant::now(), unix_ms: 1_777_642_477_000 };
        let engine = FleetEngine::new(EngineConfig::default(), now);
        let mut snapshot = engine.snapshot(now, StoreStats::default());
        snapshot.bridge = Some(BridgeInfo {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
            fw_version: "0.1.0".to_owned(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 1_000,
            node_board: NodeBoard::Carrier14,
            radio: None,
            image: None,
            version: BRIDGE_VERSION,
            trial: Trial::Settled,
        });
        snapshot.link_up = true;
        snapshot
    }

    /// A phone's feed that has taken no fix, lost as `loss` says.
    fn feed(loss: Option<FeedLoss>) -> PlatformView {
        PlatformView { fresh: false, last_fix_ms: None, accuracy_m: None, loss }
    }

    /// A heartbeating C5 in the slot `byte` names, which a test changes where its case needs.
    fn node(byte: u8) -> NodeView {
        let now = Now { mono: Instant::now(), unix_ms: 1_777_642_477_000 };
        let mut state = NodeState::new(Slot::from_u8(byte).expect("a slot"), now);
        state.mac = Some([0x02, 0x00, 0x5E, 0x10, 0x57, byte]);
        state.last_heartbeat = Some(now.mono);
        state.capabilities = Some(Capabilities::here(Board::Esp32c5));
        NodeView {
            state,
            alive: true,
            on_bus: true,
            assignable: true,
            share: None,
            adopted: false,
            starting: false,
        }
    }

    /// The view of a device on `board` holding `nodes`.
    fn fleet(board: NodeBoard, nodes: Vec<NodeView>) -> View {
        let mut snapshot = snapshot();
        snapshot.bridge.as_mut().expect("a device").node_board = board;
        snapshot.nodes = nodes;
        View::of(&snapshot, Link::Bluetooth)
    }

    /// A node of each status, in the order of `NodeStatus`.
    fn every_status() -> View {
        let caps = Capabilities::here(Board::Esp32c5);
        let on = |major| Some(Capabilities { version: Version::new(major, 0, 0), ..caps });
        let mut nodes: Vec<NodeView> = (0..10).map(node).collect();
        nodes[0].state.capabilities = on(0);
        nodes[1].state.capabilities = on(NODE_VERSION.major + 1);
        nodes[2].starting = true;
        nodes[3].state.last_heartbeat = None;
        nodes[4].on_bus = false;
        nodes[5].state.capabilities = Some(Capabilities { radio_off: true, ..caps });
        nodes[6].assignable = false;
        // Strong frames and no weak one on channel 48, for long enough to call it deaf there.
        let heard = ListenChannel {
            channel: 48,
            dwells: 1_000,
            frames: 60,
            beacons: 0,
            weakest_rssi: Some(-80),
            noise_floor_min: None,
            noise_floor_max: None,
        };
        nodes[7].state.deaf.add(&heard, true);
        nodes[8].state.reboots = 2;
        fleet(NodeBoard::Carrier14, nodes)
    }

    /// The tab at `stage` over Bluetooth, from `view`.
    fn with_device(stage: Stage, view: Option<&View>) -> ScanModel {
        let over = Some(LinkOver::Bluetooth);
        model(
            stage,
            over,
            view,
            None,
            PhoneRadios::default(),
            Units::default(),
            Host::ANDROID_PHONE,
            false,
        )
    }

    /// The tab at `stage` with no device, from `view`, the phone's radios as `radios`.
    fn alone(stage: Stage, view: Option<&View>, radios: PhoneRadios) -> ScanModel {
        model(stage, None, view, None, radios, Units::default(), Host::ANDROID_PHONE, false)
    }

    /// Each Start's lock, Wi-Fi's first.
    fn locks(shown: &ScanModel) -> [Option<&str>; 2] {
        let StartLock { wifi, wifi_bluetooth } = &shown.start_lock;
        [wifi, wifi_bluetooth].map(|lock| lock.as_ref().map(|line| line.text.as_str()))
    }

    /// Wi-Fi, Bluetooth and cell, as a phone has them and has switched them.
    const fn radios(wifi: PhoneRadio, bluetooth: PhoneRadio, cell: PhoneRadio) -> PhoneRadios {
        PhoneRadios { wifi, bluetooth, cell }
    }

    /// The view of a capture with no device, from sources on `scans`, with Bluetooth or not.
    fn phone_view(scans: &[SourceRadio], bluetooth: bool) -> View {
        let now = Now { mono: Instant::now(), unix_ms: 1_777_642_477_000 };
        // The phone's own numbers do not matter here, only that they differ.
        let ids = [PHONE_WIFI, PHONE_BLUETOOTH, PHONE_CELL];
        let sources = ids.into_iter().zip(scans);
        let sources = sources
            .map(|(id, &radio)| SourceInfo::new(id, SourceKind::Phone, radio, "Pixel 9", ""));
        let config = EngineConfig {
            auto_start: true,
            start_bluetooth: bluetooth,
            link: Some(HostLink::None),
            sources: sources.collect(),
            ..EngineConfig::default()
        };
        let snapshot = FleetEngine::new(config, now).snapshot(now, StoreStats::default());
        View::of(&snapshot, HostLink::None)
    }

    #[test]
    fn start_lock_names_lost_list_first_when_excluded_list_is_unreadable() {
        let every = [
            Stage::NoBridge,
            Stage::Connecting,
            Stage::Idle,
            Stage::WaitingForFix,
            Stage::Scanning,
            Stage::Stopping,
            Stage::Summary,
            Stage::Updating,
        ];
        let why = "the excluded ssids could not be read: start a new list in Settings";
        let lost = StartLock::both(Some(TextLine::new(why, Tone::Warning)));
        for stage in every {
            for over in [None, Some(LinkOver::Usb)] {
                let shown = start_lock(stage, over, None, PhoneRadios::default(), true);
                assert_eq!(shown, lost, "{stage:?} over {over:?}");
            }
        }
    }

    #[test]
    fn scan_model_locks_each_start_when_no_source_fits_it_with_no_device() {
        use PhoneRadio::{Absent, Off, On};
        const WIFI: &str = "turn on phone Wi-Fi in Settings, or connect a device";
        const CELL: &str = "turn on phone cell in Settings, or connect a device";
        const EITHER: &str = "turn on phone Wi-Fi or phone cell in Settings, or connect a device";
        const BT: &str = "turn on phone Bluetooth in Settings, or connect a device";
        const NONE: &str = wording::CONNECT_FIRST;
        let cases = [
            // Wi-Fi, Bluetooth, cell: each Start's lock.
            ((Off, Off, Off), [Some(EITHER), Some(EITHER)]),
            ((Off, On, Off), [Some(EITHER), Some(EITHER)]),
            ((On, Off, Off), [None, Some(BT)]),
            ((Off, Off, On), [None, Some(BT)]),
            ((On, Off, On), [None, Some(BT)]),
            ((On, On, Off), [None, None]),
            ((Off, On, On), [None, None]),
            ((On, On, On), [None, None]),
            // A phone with no cellular radio, or no Wi-Fi scanner, is told of none.
            ((Off, Off, Absent), [Some(WIFI), Some(WIFI)]),
            ((On, On, Absent), [None, None]),
            ((Absent, On, Off), [Some(CELL), Some(CELL)]),
            // With no Bluetooth scanner, no switch unlocks a scan that needs one.
            ((On, Absent, Absent), [None, Some(NONE)]),
            ((Off, Absent, Absent), [Some(WIFI), Some(NONE)]),
            ((Absent, On, Absent), [Some(NONE), Some(NONE)]),
            ((Absent, Absent, Absent), [Some(NONE), Some(NONE)]),
        ];
        for ((wifi, bluetooth, cell), said) in cases {
            for stage in [Stage::NoBridge, Stage::Summary] {
                let shown = alone(stage, None, radios(wifi, bluetooth, cell));
                assert_eq!(locks(&shown), said, "{stage:?} {wifi:?} {bluetooth:?} {cell:?}");
                // The line is there whenever some Start is not locked.
                let ready = said.contains(&None).then_some(wording::PHONE_ONLY_READY);
                assert_eq!(shown.no_device.map(|line| line.text).as_deref(), ready);
            }
        }
    }

    #[test]
    fn scan_model_says_to_cancel_the_connect_when_phone_could_scan() {
        use PhoneRadio::{Absent, Off, On};
        let (cancel, wait) = (Some(wording::CANCEL_CONNECT_FIRST), Some(wording::NOT_ANSWERED));
        for (phone, said) in [
            (radios(Absent, Absent, Absent), [wait, wait]),
            (radios(Off, Off, Off), [wait, wait]),
            (radios(On, Off, Off), [cancel, wait]),
            (radios(On, On, Off), [cancel, cancel]),
        ] {
            let over = Some(LinkOver::Bluetooth);
            let shown = model(
                Stage::Connecting,
                over,
                None,
                None,
                phone,
                Units::default(),
                Host::ANDROID_PHONE,
                false,
            );
            assert_eq!(locks(&shown), said, "{phone:?}");
            assert_eq!(shown.no_device, None);
        }
    }

    #[test]
    fn scan_model_names_no_node_and_no_link_when_capture_has_no_device() {
        use PhoneRadio::{Off, On};
        let view = phone_view(&[SourceRadio::Wifi], false);
        for stage in [Stage::WaitingForFix, Stage::Scanning, Stage::Stopping] {
            // The line holds whatever the switches say by now.
            for phone in [radios(On, Off, Off), radios(Off, Off, Off)] {
                let shown = alone(stage, Some(&view), phone);
                let line = TextLine::new(wording::PHONE_ONLY, Tone::Hint);
                assert_eq!(shown.no_device, Some(line), "{stage:?}");
                assert_eq!(shown.nodes_line, None);
                assert_eq!((shown.nodes_ok, shown.nodes_total), (0, 0));
                assert_eq!((shown.faults, shown.notes), (vec![], vec![]));
            }
        }
    }

    #[test]
    fn scan_model_shows_nodes_and_no_line_when_a_device_is_held() {
        let phone = radios(PhoneRadio::On, PhoneRadio::On, PhoneRadio::On);
        let view = View::of(&snapshot(), Link::Bluetooth);
        for stage in [Stage::Idle, Stage::WaitingForFix, Stage::Scanning, Stage::Summary] {
            let over = Some(LinkOver::Bluetooth);
            let shown = model(
                stage,
                over,
                Some(&view),
                None,
                phone,
                Units::default(),
                Host::ANDROID_PHONE,
                false,
            );
            assert_eq!(shown.no_device, None, "{stage:?}");
            assert_eq!(shown.nodes_line.map(|line| line.text).as_deref(), Some("0 of 0 ok"));
        }
    }

    #[test]
    fn scan_model_marks_as_many_nodes_ok_as_it_counts_when_each_has_another_status() {
        let view = every_status();
        let mut channels = ChannelSet::empty();
        channels.insert(index_of(48).expect("in the scan table"));
        let shown = with_device(Stage::Scanning, Some(&view));
        let tones: Vec<(NodeStatus, Tone)> = view
            .nodes
            .iter()
            .zip(&shown.nodes)
            .map(|(row, mark)| (row.status, mark.tone))
            .collect();
        assert_eq!(
            tones,
            [
                (NodeStatus::NeedsUpdate, Tone::Fault),
                (NodeStatus::HostBehind, Tone::Fault),
                (NodeStatus::Starting, Tone::Hint),
                (NodeStatus::NoHeartbeat, Tone::Warning),
                (NodeStatus::OffBus, Tone::Warning),
                (NodeStatus::RadioOff, Tone::Fault),
                (NodeStatus::Stale, Tone::Warning),
                (NodeStatus::Deaf { channels }, Tone::Ok),
                (NodeStatus::Rebooted { times: 2 }, Tone::Ok),
                (NodeStatus::Alive, Tone::Ok),
            ]
        );
        let ok = tones.iter().filter(|(_, tone)| *tone == Tone::Ok).count();
        assert_eq!((count(ok), count(shown.nodes.len())), (shown.nodes_ok, shown.nodes_total));
    }

    #[test]
    fn scan_model_marks_a_node_ok_when_it_is_ready_and_hot() {
        let mut hot = node(0);
        hot.state.die_temp = DieTemp::from_c(80);
        let view = fleet(NodeBoard::Carrier14, vec![hot]);
        // The heat raises the severity, which the mark does not follow.
        assert_eq!(view.nodes[0].status, NodeStatus::Alive);
        assert_eq!(view.nodes[0].severity, Severity::Warning);
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!((shown.nodes[0].tone, shown.nodes_ok), (Tone::Ok, 1));
    }

    #[test]
    fn scan_model_marks_a_node_by_its_severity_when_it_is_not_ready() {
        let mut stale = node(0);
        stale.assignable = false;
        let shown = with_device(Stage::Scanning, Some(&fleet(NodeBoard::Carrier14, vec![stale])));
        assert_eq!((shown.nodes[0].tone, shown.nodes_ok), (Tone::Warning, 0));
    }

    #[test]
    fn scan_model_marks_a_node_as_a_hint_when_it_is_starting() {
        let mut starting = node(0);
        starting.starting = true;
        let view = fleet(NodeBoard::Carrier14, vec![starting]);
        assert_eq!(view.nodes[0].severity, Severity::Ok);
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!((shown.nodes[0].tone, shown.nodes_ok), (Tone::Hint, 0));
    }

    #[test]
    fn scan_model_places_a_mark_by_its_tile_when_carrier_has_ten_slots() {
        // B1 is byte 7, the sixth place on a ten-slot carrier.
        let view = fleet(NodeBoard::Carrier10, vec![node(0), node(7)]);
        let shown = with_device(Stage::Scanning, Some(&view));
        let placed: Vec<(u8, &str)> =
            shown.nodes.iter().map(|mark| (mark.tile, mark.label.as_str())).collect();
        assert_eq!((shown.slots, placed), (10, vec![(0, "N1"), (5, "N6")]));
    }

    #[test]
    fn scan_model_marks_no_node_and_no_slot_when_there_is_no_device() {
        // A view with a fleet too: the marks go by the device held, as the nodes line does.
        for view in [phone_view(&[SourceRadio::Wifi], false), every_status()] {
            for stage in [Stage::WaitingForFix, Stage::Scanning, Stage::Stopping] {
                let shown = alone(stage, Some(&view), PhoneRadios::default());
                assert_eq!((shown.slots, shown.nodes), (0, vec![]), "{stage:?}");
            }
        }
    }

    #[test]
    fn scan_headline_says_what_the_phone_scans_when_capture_has_no_device() {
        use SourceRadio::{Bluetooth, Cellular, Wifi};
        let cases: [(&[SourceRadio], bool, &str); 5] = [
            (&[Wifi], false, "scan wifi"),
            (&[Wifi, Cellular], false, "scan wifi"),
            (&[Wifi, Bluetooth], true, "scan wifi + bt"),
            (&[Cellular], false, "scan cell"),
            (&[Bluetooth, Cellular], true, "scan cell + bt"),
        ];
        for (scans, bluetooth, said) in cases {
            let view = phone_view(scans, bluetooth);
            let shown = alone(Stage::Scanning, Some(&view), PhoneRadios::default());
            assert_eq!(shown.headline, TextLine::new(said, Tone::Ok));
        }
        // Never `idle - waiting for nodes`.
        let summary = alone(Stage::Summary, None, PhoneRadios::default());
        assert_eq!(summary.headline.text, wording::NO_BRIDGE);
    }

    #[test]
    fn scan_model_locks_start_when_no_node_is_ready() {
        let view = View::of(&snapshot(), Link::Bluetooth);
        let shown = with_device(Stage::Idle, Some(&view));
        assert_eq!(locks(&shown), [Some(wording::NO_NODE_READY), Some(wording::NO_NODE_READY)]);
        assert_eq!(shown.headline.text, "idle - waiting for nodes");
    }

    #[test]
    fn scan_model_leaves_the_link_to_the_header_when_the_header_says_why_it_is_down() {
        let fault = Fault::StoreDropped { rows: 3 };
        let note = Note::DeafRecalibrated { node: "N4".to_owned(), channels: vec![6] };
        let causes =
            [DisconnectCause::Other, DisconnectCause::StaleBond, DisconnectCause::UsbTookBridge];
        for cause in causes {
            let mut snapshot = snapshot();
            snapshot.link_up = false;
            snapshot.link_error = Some("the transport's account".to_owned());
            snapshot.link_cause = Some(cause);
            let mut view = View::of(&snapshot, Link::Bluetooth);
            // Only the link's own line, a fault or a note, then one of each beside it.
            view.faults.retain(|fault| matches!(fault, Fault::LinkDown(_)));
            view.notes.retain(|note| matches!(note, Note::UsbHoldsBridge));
            assert_eq!(view.faults.len() + view.notes.len(), 1, "{cause:?}");
            view.faults.push(fault.clone());
            view.notes.push(note.clone());

            let shown = with_device(Stage::Scanning, Some(&view));
            assert_eq!(
                shown.faults,
                [TextLine::new(wording::fault(&fault, Host::ANDROID_PHONE), Tone::Fault)]
            );
            assert_eq!(shown.notes, [TextLine::new(wording::note(&note), Tone::Hint)]);
        }
    }

    #[test]
    fn scan_model_locks_start_when_an_update_runs() {
        let view = View::of(&snapshot(), Link::Bluetooth);
        let shown = with_device(Stage::Updating, Some(&view));
        let updating = Some(update_words::UPDATE_RUNNING);
        assert_eq!(locks(&shown), [updating, updating]);
        assert_eq!(shown.headline.text, update_words::UPDATE_RUNNING);
    }

    #[test]
    fn scan_model_asks_for_phone_location_when_feed_reports_denied() {
        let mut snapshot = snapshot();
        snapshot.platform = Some(feed(Some(FeedLoss::Denied)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = with_device(Stage::Idle, Some(&view));
        assert_eq!(shown.location_remedy, Some(LocationRemedy::Grant));
        assert_eq!(shown.position.text, "pos none: location permission refused");

        snapshot.platform = Some(feed(Some(FeedLoss::Disabled)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = with_device(Stage::Idle, Some(&view));
        assert_eq!(shown.location_remedy, Some(LocationRemedy::TurnOn));
    }

    #[test]
    fn scan_model_asks_for_precise_location_when_feed_reports_approximate() {
        let mut snapshot = snapshot();
        snapshot.platform = Some(feed(Some(FeedLoss::Approximate)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = with_device(Stage::Idle, Some(&view));
        assert_eq!(shown.location_remedy, Some(LocationRemedy::Precise));
        assert_eq!(shown.position.text, "pos none: precise location needed");
    }

    /// A view whose rows the phone's fix places, `accuracy_m` its reported accuracy.
    fn placed_by_phone(accuracy_m: Option<f64>) -> View {
        let mut view = View::of(&snapshot(), Link::Bluetooth);
        // Synthetic, mid-ocean.
        view.position = PositionView {
            located: true,
            source: PositionSource::Platform,
            lat: Some(10.0),
            lon: Some(-40.0),
            accuracy_m,
            fix_at_ms: Some(view.now_ms),
        };
        view
    }

    #[test]
    fn scan_model_marks_phone_accuracy_with_plus_minus_when_phone_places_rows() {
        let view = placed_by_phone(Some(4.0));
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(shown.position.text, "pos (phone) ±4 m");
        // The notification is the phone's own, so it does not name the phone.
        assert_eq!(shown.notice_position, "pos ±4 m");

        let view = placed_by_phone(None);
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(shown.position.text, "pos (phone)");
        assert_eq!(shown.notice_position, "pos fix");
    }

    #[test]
    fn scan_model_names_the_ipad_when_host_is_an_ipad() {
        let on_ipad = |stage, view: &View| {
            let over = Some(LinkOver::Bluetooth);
            let radios = PhoneRadios::default();
            model(stage, over, Some(view), None, radios, Units::default(), Host::IPAD, false)
        };
        let fixed = on_ipad(Stage::Scanning, &placed_by_phone(Some(4.0)));
        assert_eq!(fixed.position.text, "pos (iPad) ±4 m");
        assert_eq!(fixed.notice_position, "pos ±4 m");
        let fixed = on_ipad(Stage::Scanning, &placed_by_phone(None));
        assert_eq!(fixed.position.text, "pos (iPad)");

        for (loss, position, wait) in [
            (None, "pos none", "waiting for the iPad's location"),
            (
                Some(FeedLoss::Disabled),
                "pos none: the iPad's location is off",
                "iPad: the iPad's location is off",
            ),
            (
                Some(FeedLoss::Unavailable),
                "pos none: the iPad cannot find its location",
                "iPad: the iPad cannot find its location",
            ),
        ] {
            let mut snapshot = snapshot();
            snapshot.platform = Some(feed(loss));
            let shown = on_ipad(Stage::WaitingForFix, &View::of(&snapshot, Link::Bluetooth));
            assert_eq!(shown.position.text, position);
            assert_eq!(shown.notice_position, position);
            assert_eq!(shown.fix_wait.expect("a wait").line.text, wait);
        }
    }

    #[test]
    fn scan_model_words_notice_position_as_position_when_phone_does_not_place_rows() {
        let mut view = View::of(&snapshot(), Link::Bluetooth);
        view.position =
            PositionView { source: PositionSource::Gps, ..placed_by_phone(None).position };
        view.receiver = Some(ReceiverView {
            summary: ReceiverSummary::Positioning { satellites: Some(9) },
            status: ReceiverStatus::Reading {
                fix: FixShown::ThreeD { augmented: Augmentation::None },
                silent_secs: None,
            },
            port: ReceiverPort::Bridge,
            sentences: 10,
            rejected: 0,
            sky: None,
        });
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(shown.position.text, "pos (device), 9 sats");
        assert_eq!(shown.notice_position, shown.position.text);

        let mut snapshot = snapshot();
        snapshot.platform = Some(feed(Some(FeedLoss::Denied)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = with_device(Stage::Idle, Some(&view));
        assert_eq!(shown.notice_position, "pos none: location permission refused");

        let shown = alone(Stage::NoBridge, None, PhoneRadios::default());
        assert_eq!(shown.notice_position, "pos none");
    }

    #[test]
    fn scan_model_scans_bluetooth_when_capture_was_started_with_it() {
        let mut view = View::of(&snapshot(), Link::Bluetooth);
        view.scans_bluetooth = true;
        // The planner scans Wi-Fi alone while a receiver on the phone has the Bluetooth.
        for scan in [
            ScanShown::WifiBluetooth { node: Some("N7".to_owned()) },
            ScanShown::WifiBluetooth { node: None },
            ScanShown::Wifi,
            ScanShown::Stopped,
        ] {
            view.fleet.scan = scan;
            let shown = with_device(Stage::Scanning, Some(&view));
            assert!(shown.scans_bluetooth, "{:?}", view.fleet.scan);
        }

        view.scans_bluetooth = false;
        view.fleet.scan = ScanShown::WifiBluetooth { node: None };
        let shown = with_device(Stage::Scanning, Some(&view));
        assert!(!shown.scans_bluetooth);
        assert!(!alone(Stage::NoBridge, None, PhoneRadios::default()).scans_bluetooth);
    }

    #[test]
    fn scan_model_words_the_headline_when_plan_asks_for_bluetooth() {
        let mut view = View::of(&snapshot(), Link::Bluetooth);
        view.fleet.scan = ScanShown::WifiBluetooth { node: Some("N7".to_owned()) };
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(shown.headline.text, "scan wifi + bt");

        view.fleet.scan = ScanShown::WifiBluetooth { node: None };
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(shown.headline.text, "scan wifi + bt waiting for a second node");
    }

    #[test]
    fn scan_model_headline_names_bluetooth_when_a_phone_source_has_it() {
        use wartui_app::view::SourceRow;
        use wartui_core::record::{SourceId, SourceKind, SourceRadio};
        use wartui_core::source::SourceState;

        let mut view = View::of(&snapshot(), Link::Bluetooth);
        let row = SourceRow {
            id: SourceId(3),
            kind: SourceKind::Phone,
            radio: SourceRadio::Bluetooth,
            state: SourceState::Running,
            recorded: 0,
            lost: 0,
            has_bluetooth: true,
        };
        view.sources = vec![row];
        let headline = |view: &View| with_device(Stage::Scanning, Some(view)).headline.text;
        // The fleet is asked for Wi-Fi alone. One another host moved reads otherwise until it
        // takes the request.
        for scan in [
            ScanShown::WifiBluetooth { node: Some("N7".to_owned()) },
            ScanShown::WifiBluetooth { node: None },
            ScanShown::Wifi,
        ] {
            view.fleet.scan = scan;
            assert_eq!(headline(&view), "scan wifi + bt", "{:?}", view.fleet.scan);
        }
        view.fleet.scan = ScanShown::Stopped;
        assert_eq!(headline(&view), "scan stopped");

        view.sources[0].has_bluetooth = false;
        view.fleet.scan = ScanShown::Wifi;
        assert_eq!(headline(&view), "scan wifi", "nobody has it");
    }

    #[test]
    fn summary_model_carries_bluetooth_when_capture_was_started_with_it() {
        let report = StoreReport { written: 40, dropped: 2, failed: 1, ..Default::default() };
        let mut stats = CaptureStats { elapsed_s: 61, ..Default::default() };
        stats.totals.unique_wifi = 9;
        stats.totals.wifi_by_band = WifiBandTotals { ghz2_4: 5, ghz5: 4, ghz6: 1 };
        stats.totals.wifi_sightings = 30;
        let of =
            |stats: &CaptureStats| SummaryModel::of("capture.db".to_owned(), &report, None, stats);

        let shown = of(&stats);
        assert_eq!((shown.written, shown.dropped, shown.elapsed_s), (40, 3, 61));
        assert_eq!((shown.unique_wifi, shown.wifi_sightings), (9, 30));
        assert_eq!(shown.unique_wifi_by_band, stats.totals.wifi_by_band);
        assert_eq!(shown.bluetooth, None);

        // Started with it and none heard: shown as zeros.
        stats.scans_bluetooth = true;
        assert_eq!(of(&stats).bluetooth, Some(BluetoothTotals { unique: 0, sightings: 0 }));
        stats.totals.unique_bluetooth = 6;
        stats.totals.bluetooth_sightings = 10;
        assert_eq!(of(&stats).bluetooth, Some(BluetoothTotals { unique: 6, sightings: 10 }));
    }

    #[test]
    fn scan_model_never_names_the_bridge_receiver_when_bridge_has_none() {
        let mut snapshot = snapshot();
        snapshot.gps = Some(GpsView {
            status: GpsStatus::NoReceiver,
            counters: GpsCounters::default(),
            last_fix_ms: None,
            settled: None,
            pinned_baud: false,
            sky: Sky::default(),
            heard_ms: None,
            max_age: Duration::from_secs(5),
            via_bridge: true,
            rate_hz: None,
            written_rate_hz: None,
            rate_below_since_ms: None,
        });
        for platform in [None, Some(feed(None))] {
            snapshot.platform = platform;
            let view = View::of(&snapshot, Link::Bluetooth);
            for stage in [Stage::Idle, Stage::WaitingForFix] {
                let shown = with_device(stage, Some(&view));
                assert_eq!(shown.position.text, "pos none");
                let wait = shown.fix_wait.map(|wait| wait.line.text).unwrap_or_default();
                for text in [&shown.position.text, &shown.headline.text, &wait] {
                    let named =
                        ["bridge", "device", "receiver"].iter().any(|word| text.contains(word));
                    assert!(!named, "{text}");
                }
            }
        }
    }

    #[test]
    fn scan_model_lists_source_lines_when_view_has_host_sources() {
        use wartui_core::engine::SourceView;
        use wartui_core::record::{SourceId, SourceKind, SourceRadio};
        use wartui_core::source::SourceState;

        let source = |id, radio, state| SourceView {
            id: SourceId(id),
            kind: SourceKind::Phone,
            radio,
            // What the source calls itself, which no line shows.
            name: "android.net.wifi".to_owned(),
            state,
            recorded: 1_204,
            deduplicated: 0,
            excluded: 0,
            dropped: 0,
            refused: 0,
            has_bluetooth: false,
        };
        let mut snapshot = snapshot();
        snapshot.sources = vec![
            source(2, SourceRadio::Wifi, SourceState::Running),
            source(3, SourceRadio::Bluetooth, SourceState::Refused),
        ];
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(
            shown.sources,
            [
                TextLine::new("phone Wi-Fi 1,204", Tone::Ok),
                TextLine::new("phone Bluetooth not allowed", Tone::Warning),
            ]
        );
    }

    #[test]
    fn scan_model_shows_phone_wifi_not_allowed_when_source_reports_refused() {
        use wartui_core::engine::SourceView;
        use wartui_core::record::{SourceId, SourceKind, SourceRadio};
        use wartui_core::source::SourceState;

        // A refused permission is a state, worded here, never an error's text.
        let mut snapshot = snapshot();
        snapshot.sources = vec![SourceView {
            id: SourceId(2),
            kind: SourceKind::Phone,
            radio: SourceRadio::Wifi,
            name: "Pixel 9".to_owned(),
            state: SourceState::Refused,
            recorded: 0,
            deduplicated: 0,
            excluded: 0,
            dropped: 0,
            refused: 0,
            has_bluetooth: false,
        }];
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(shown.sources, [TextLine::new("phone Wi-Fi not allowed", Tone::Warning)]);
        assert_eq!(wording::jargon_in(&shown.sources[0].text), None);
    }

    #[test]
    fn scan_model_lists_no_source_lines_when_only_fleet_scans() {
        let view = View::of(&snapshot(), Link::Bluetooth);
        let shown = with_device(Stage::Scanning, Some(&view));
        assert!(shown.sources.is_empty(), "{:?}", shown.sources);
        assert!(alone(Stage::NoBridge, None, PhoneRadios::default()).sources.is_empty());
    }

    #[test]
    fn scan_model_carries_wifi_band_estimates_when_view_counts_them() {
        let mut view = View::of(&snapshot(), Link::Bluetooth);
        view.totals.unique_wifi = 9;
        view.totals.wifi_by_band = WifiBandTotals { ghz2_4: 4, ghz5: 3, ghz6: u64::MAX };
        let shown = with_device(Stage::Scanning, Some(&view));
        assert_eq!(shown.unique_wifi, 9);
        assert_eq!(shown.unique_wifi_by_band, view.totals.wifi_by_band);
        let none = alone(Stage::NoBridge, None, PhoneRadios::default());
        assert_eq!(none.unique_wifi_by_band, WifiBandTotals::default());
    }
}
