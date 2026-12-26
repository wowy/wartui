//! The Scan tab: what the capture, or the watch before it, shows, as plain data.
//!
//! **Pure.** [`model`] builds it from the stage, the `View` and the feed's state the view
//! carries, and reads no clock, so a test states what a screen shows from a snapshot.
//!
//! **Start is locked until a capture could run**: a bridge announced, the link up, the bridge
//! readable past its frozen core, and a node ready. [`ScanModel::can_start`] says which is missing,
//! and the app refuses a Start it locks.

use wartui_app::view::{
    CaptureStats, ChannelBar, Fault, NodeStatus, SourceRow, Totals, View, WifiBandTotals,
};
use wartui_core::engine::StopReason;
use wartui_core::feed::FeedLoss;
use wartui_core::record::SourceRadio;
use wartui_core::store::StoreReport;

use crate::flow::Stage;
use crate::model::{TextLine, Tone};
use crate::settings::Units;
use crate::wording;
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
    /// `13 of 14 ok   N4 stale`.
    pub nodes_line: TextLine,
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
    /// Why Start is locked, when it is.
    pub can_start: Option<TextLine>,
    /// What the phone can offer when its location feed is lost.
    pub location_remedy: Option<LocationRemedy>,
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

/// The Scan tab at `stage`, from `view`, the watch's or the capture's latest, and `summary`, the
/// last capture stopped, its lengths in `units`.
#[must_use]
pub fn model(
    stage: Stage,
    view: Option<&View>,
    summary: Option<&SummaryModel>,
    units: Units,
) -> ScanModel {
    let (ok, others) = view.map(nodes).unwrap_or_default();
    let total = view.map_or(0, |view| count(view.nodes.len()));
    let elapsed_s = view.filter(|_| runs(stage)).map(elapsed);
    let totals = view.map(|view| view.totals).unwrap_or_default();
    ScanModel {
        headline: headline(stage, view, ok, total),
        position: view.map_or_else(
            || TextLine::new(NO_POSITION, Tone::Hint),
            |view| {
                let tone = if view.position.located { Tone::Ok } else { Tone::Warning };
                TextLine::new(wording::position(view, units), tone)
            },
        ),
        notice_position: view
            .map_or_else(|| NO_POSITION.to_owned(), |view| wording::notice_position(view, units)),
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
        nodes_line: TextLine::new(
            wording::nodes_line(ok, total, &others),
            if others.is_empty() { Tone::Text } else { Tone::Warning },
        ),
        faults: view.map_or_else(Vec::new, wording::faults),
        notes: view.map_or_else(Vec::new, wording::notes),
        sources: view
            .map_or_else(Vec::new, |view| view.sources.iter().map(wording::source_line).collect()),
        fix_wait: view.filter(|_| stage == Stage::WaitingForFix).map(|view| FixWaitModel {
            line: TextLine::new(wording::fix_wait(view), Tone::Warning),
            waited_s: elapsed(view),
        }),
        summary: summary.filter(|_| stage == Stage::Summary).cloned(),
        can_start: can_start(stage, view),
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

/// Why Start is locked at `stage` with `view`, or `None` when a capture could start.
#[must_use]
pub fn can_start(stage: Stage, view: Option<&View>) -> Option<TextLine> {
    let locked = |why: &str| Some(TextLine::new(why, Tone::Warning));
    match stage {
        Stage::NoBridge => return locked(wording::NO_BRIDGE),
        Stage::Connecting => return locked(wording::NOT_ANSWERED),
        Stage::WaitingForFix | Stage::Scanning => return locked(wording::SCAN_RUNNING),
        Stage::Stopping => return locked(wording::SCAN_STOPPING),
        Stage::Updating => return locked(update_words::UPDATE_RUNNING),
        Stage::Idle | Stage::Summary => {}
    }
    let Some(view) = view else { return locked(wording::NOT_ANSWERED) };
    if let Some(incompatible) =
        view.faults.iter().find(|fault| matches!(fault, Fault::BridgeIncompatible { .. }))
    {
        return Some(TextLine::new(wording::fault(incompatible), Tone::Fault));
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

/// The headline at `stage`.
fn headline(stage: Stage, view: Option<&View>, ok: u32, total: u32) -> TextLine {
    match stage {
        Stage::NoBridge => TextLine::new(wording::NO_BRIDGE, Tone::Hint),
        Stage::Connecting => TextLine::new(wording::CONNECTING, Tone::Hint),
        Stage::Idle | Stage::Summary => {
            let tone = if ok > 0 { Tone::Text } else { Tone::Warning };
            TextLine::new(wording::idle(ok, total), tone)
        }
        Stage::WaitingForFix => TextLine::new(wording::WAITING_FOR_FIX, Tone::Warning),
        Stage::Scanning => match view {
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
    // A deaf node still scans, and hears its other channels in full.
    let ready = |status| {
        matches!(status, NodeStatus::Alive | NodeStatus::Rebooted { .. } | NodeStatus::Deaf { .. })
    };
    let ok = view.nodes.iter().filter(|node| ready(node.status)).count();
    let others = view
        .nodes
        .iter()
        .filter(|node| !ready(node.status))
        .map(|node| (node.name().to_owned(), node.status))
        .collect();
    (count(ok), others)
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
        ReceiverView, ScanShown,
    };
    use wartui_bridge::{BridgeInfo, DisconnectCause};
    use wartui_core::engine::{EngineConfig, FleetEngine, Now, PlatformView, Snapshot, StoreStats};
    use wartui_core::gps::{GpsCounters, GpsStatus, GpsView};
    use wartui_core::nmea::Sky;
    use wartui_core::position::PositionSource;
    use wartui_proto::bus::NodeBoard;
    use wartui_proto::link::{BRIDGE_VERSION, LoopPhase, Trial};
    use wartui_proto::reset::ResetCause;

    use super::*;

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

    #[test]
    fn scan_model_locks_start_when_no_node_is_ready() {
        let view = View::of(&snapshot(), Link::Bluetooth);
        let shown = model(Stage::Idle, Some(&view), None, Units::default());
        assert_eq!(shown.can_start.map(|line| line.text), Some(wording::NO_NODE_READY.to_owned()));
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

            let shown = model(Stage::Scanning, Some(&view), None, Units::default());
            assert_eq!(shown.faults, [TextLine::new(wording::fault(&fault), Tone::Fault)]);
            assert_eq!(shown.notes, [TextLine::new(wording::note(&note), Tone::Hint)]);
        }
    }

    #[test]
    fn scan_model_locks_start_when_an_update_runs() {
        let view = View::of(&snapshot(), Link::Bluetooth);
        let shown = model(Stage::Updating, Some(&view), None, Units::default());
        let lock = shown.can_start.map(|line| line.text);
        assert_eq!(lock.as_deref(), Some(update_words::UPDATE_RUNNING));
        assert_eq!(shown.headline.text, update_words::UPDATE_RUNNING);
    }

    #[test]
    fn scan_model_asks_for_phone_location_when_feed_reports_denied() {
        let mut snapshot = snapshot();
        snapshot.platform = Some(feed(Some(FeedLoss::Denied)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = model(Stage::Idle, Some(&view), None, Units::default());
        assert_eq!(shown.location_remedy, Some(LocationRemedy::Grant));
        assert_eq!(shown.position.text, "pos none: location permission refused");

        snapshot.platform = Some(feed(Some(FeedLoss::Disabled)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = model(Stage::Idle, Some(&view), None, Units::default());
        assert_eq!(shown.location_remedy, Some(LocationRemedy::TurnOn));
    }

    #[test]
    fn scan_model_asks_for_precise_location_when_feed_reports_approximate() {
        let mut snapshot = snapshot();
        snapshot.platform = Some(feed(Some(FeedLoss::Approximate)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = model(Stage::Idle, Some(&view), None, Units::default());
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
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert_eq!(shown.position.text, "pos (phone) ±4 m");
        // The notification is the phone's own, so it does not name the phone.
        assert_eq!(shown.notice_position, "pos ±4 m");

        let view = placed_by_phone(None);
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert_eq!(shown.position.text, "pos (phone)");
        assert_eq!(shown.notice_position, "pos fix");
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
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert_eq!(shown.position.text, "pos (device), 9 sats");
        assert_eq!(shown.notice_position, shown.position.text);

        let mut snapshot = snapshot();
        snapshot.platform = Some(feed(Some(FeedLoss::Denied)));
        let view = View::of(&snapshot, Link::Bluetooth);
        let shown = model(Stage::Idle, Some(&view), None, Units::default());
        assert_eq!(shown.notice_position, "pos none: location permission refused");

        let shown = model(Stage::NoBridge, None, None, Units::default());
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
            let shown = model(Stage::Scanning, Some(&view), None, Units::default());
            assert!(shown.scans_bluetooth, "{:?}", view.fleet.scan);
        }

        view.scans_bluetooth = false;
        view.fleet.scan = ScanShown::WifiBluetooth { node: None };
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert!(!shown.scans_bluetooth);
        assert!(!model(Stage::NoBridge, None, None, Units::default()).scans_bluetooth);
    }

    #[test]
    fn scan_model_words_the_headline_when_plan_asks_for_bluetooth() {
        let mut view = View::of(&snapshot(), Link::Bluetooth);
        view.fleet.scan = ScanShown::WifiBluetooth { node: Some("N7".to_owned()) };
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert_eq!(shown.headline.text, "scan wifi + bt");

        view.fleet.scan = ScanShown::WifiBluetooth { node: None };
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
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
        let headline =
            |view: &View| model(Stage::Scanning, Some(view), None, Units::default()).headline.text;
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
                let shown = model(stage, Some(&view), None, Units::default());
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
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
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
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert_eq!(shown.sources, [TextLine::new("phone Wi-Fi not allowed", Tone::Warning)]);
        assert_eq!(wording::jargon_in(&shown.sources[0].text), None);
    }

    #[test]
    fn scan_model_lists_no_source_lines_when_only_fleet_scans() {
        let view = View::of(&snapshot(), Link::Bluetooth);
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert!(shown.sources.is_empty(), "{:?}", shown.sources);
        assert!(model(Stage::NoBridge, None, None, Units::default()).sources.is_empty());
    }

    #[test]
    fn scan_model_carries_wifi_band_estimates_when_view_counts_them() {
        let mut view = View::of(&snapshot(), Link::Bluetooth);
        view.totals.unique_wifi = 9;
        view.totals.wifi_by_band = WifiBandTotals { ghz2_4: 4, ghz5: 3, ghz6: u64::MAX };
        let shown = model(Stage::Scanning, Some(&view), None, Units::default());
        assert_eq!(shown.unique_wifi, 9);
        assert_eq!(shown.unique_wifi_by_band, view.totals.wifi_by_band);
        let none = model(Stage::NoBridge, None, None, Units::default());
        assert_eq!(none.unique_wifi_by_band, WifiBandTotals::default());
    }
}
