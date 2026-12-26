use wartui_bridge::{BridgeCore, BridgeInfo, DisconnectCause};
use wartui_proto::bus::{Compat, NodeBoard, RecordKind, Security, Slot};
use wartui_proto::fan::FanStats;
use wartui_proto::fleet::{ScanMode, Share};
use wartui_proto::link::{BluetoothStatus, BridgeHealth, PowerOutcome, SdFormatOutcome, SdStatus};
use wartui_proto::node::ASSIGNED_BEAT_MS;
#[cfg(doc)]
use wartui_proto::plan::SCAN_CHANNELS;
use wartui_proto::plan::{ChannelPool, ChannelSet, NUM_SCAN_CHANNELS, PlanSettings};
use wartui_proto::sd::SdSpeed;

#[cfg(doc)]
use super::rx::DUPLICATE_BATCH_WINDOW_US;
use super::{FleetEngine, NodeState, Now, StopReason, StoreStats};
use crate::feed::{FeedAt, FeedLoss, FixFeed};
use crate::gps::{Gps, GpsStatus, GpsView};
use crate::health::Health;
use crate::record::{Observation, SourceId, SourceKind, SourceRadio, ssid_text};
use crate::source::SourceState;

/// Running totals, all of them since the engine started.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// Node records the bridge forwarded.
    pub frames: u64,
    /// Wi-Fi and BLE sightings recorded. Cells are counted apart ([`Self::cell_observations`]).
    pub observations: u64,
    /// Of [`Self::observations`], the Wi-Fi sightings.
    pub wifi_observations: u64,
    /// Of [`Self::observations`], the BLE sightings.
    pub ble_observations: u64,
    /// Cell sightings recorded, which only a host source makes. Not in [`Self::observations`].
    pub cell_observations: u64,
    /// Records that parsed as heartbeats.
    pub heartbeats: u64,
    /// Records of an unknown type, or that would not parse.
    pub undecodable: u64,
    /// Records in a layout this build does not read: a wrong length, or a sighting batch from a
    /// node once its heartbeat has named another major or minor. A half-flashed fleet looks like
    /// this, and nothing else says so. A heartbeat naming another major or minor is not counted:
    /// its node is shown instead.
    pub incompatible: u64,
    /// USB frames that failed their checksum while the link was up.
    pub garbled: u64,
    /// Sighting batches lost between nodes and the host, from `seq` gaps after a live batch.
    /// Records the bridge evicted with no host reading are its `dropped_tx`.
    pub batches_lost: u64,
    /// Sighting batches dropped as resends of the batch before ([`DUPLICATE_BATCH_WINDOW_US`]).
    /// Not in `batches_lost`, since nothing was lost.
    pub duplicate_batches: u64,
    /// Access points heard with no pending-buffer room, once per dwell. Mostly delay, not loss: an
    /// address turned away is not in the dedup ring, so the next dwell reports it. Steady growth
    /// means the buffer is too small for the area.
    pub wifi_refused: u64,
    /// The same for advertisers and the Bluetooth scan's buffer, once per scan.
    pub ble_refused: u64,
}

/// A node as of one snapshot.
///
/// The flags are carried because the UI cannot re-derive them. A node can stream observations yet
/// hold no share. And the liveness timeout is engine configuration the snapshot does not carry.
#[derive(Debug, Clone)]
pub struct NodeView {
    /// Everything known about the node.
    pub state: NodeState,
    /// Whether it has heartbeated inside the topology timeout and is on the bus
    /// ([`FleetEngine::is_alive`]).
    pub alive: bool,
    /// Whether its slot is on the bus, as far as the bridge has said ([`FleetEngine::on_bus`]).
    pub on_bus: bool,
    /// Whether the P4 deals it a share, as far as this host can tell
    /// ([`FleetEngine::is_assignable`]).
    pub assignable: bool,
    /// The share the bridge's last plan gives its slot, if any.
    pub share: Option<Share>,
    /// Whether its latest live heartbeat holds [`Self::share`]'s epoch: it took the share.
    pub adopted: bool,
    /// Whether it has never heartbeated and was first heard under two heartbeat periods
    /// ([`ASSIGNED_BEAT_MS`]) ago: its sightings arrive first at every run start.
    pub starting: bool,
}

/// A receiver on the host beside the fleet, as of one snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceView {
    /// Its row key.
    pub id: SourceId,
    /// Who it is.
    pub kind: SourceKind,
    /// What it hears with.
    pub radio: SourceRadio,
    /// What it calls itself.
    pub name: String,
    /// What it last said it is doing, or [`SourceState::Silent`] once it has said nothing for a
    /// while. Once the run has ended, what it was doing then: the end turns every source off.
    pub state: SourceState,
    /// Sightings recorded.
    pub recorded: u64,
    /// Sightings its deduplication suppressed.
    pub deduplicated: u64,
    /// Wi-Fi sightings of an excluded SSID, never recorded.
    pub excluded: u64,
    /// Sightings its feed dropped full.
    pub dropped: u64,
    /// Sightings refused as too old, at the feed's push or when the engine took them.
    pub refused: u64,
    /// Whether it has the run's Bluetooth, for the whole run, so the fleet scans Wi-Fi alone.
    pub has_bluetooth: bool,
}

/// One node sighting in [`Snapshot::tail`].
#[derive(Debug, Clone, PartialEq)]
pub struct TailEntry {
    /// The slot it reported from.
    pub slot: Slot,
    /// Unix milliseconds of receipt.
    pub rx_at_ms: i64,
    /// The observed BSSID.
    pub bssid: [u8; 6],
    /// SSID as [`ssid_text`] renders it, for human eyes. The store keeps the bytes. Empty means
    /// hidden, so padding must be gone by here.
    pub ssid: String,
    /// What its security amounts to.
    pub security: Security,
    /// Channel, or 0 for BLE.
    pub channel: u16,
    /// Signal strength as the node measured it.
    pub rssi: i16,
    /// Wi-Fi or BLE.
    pub kind: RecordKind,
}

/// Approximate distinct Wi-Fi BSSIDs, counted independently in each recognized band.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WifiBandEstimates {
    /// 2.4 GHz: 2400 to 2500 MHz.
    pub ghz2_4: u64,
    /// 5 GHz: 4900 to 5900 MHz.
    pub ghz5: u64,
    /// 6 GHz: 5925 to 7125 MHz.
    pub ghz6: u64,
}

/// What the UI renders. Rebuilt on a tick, never streamed row by row.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// The bridge, once it has announced itself.
    pub bridge: Option<BridgeInfo>,
    /// The core of the bridge reached, while its last `Ready` went unread: it shares only the
    /// frozen core with this host, so [`Self::bridge`] is `None` and the link down.
    pub incompatible: Option<BridgeCore>,
    /// Whether the link is currently up.
    pub link_up: bool,
    /// Why it went down, if it did.
    pub link_error: Option<String>,
    /// What the transport knew of why it went down, beside [`Self::link_error`]'s words. `None`
    /// while it is up. The view reads [`DisconnectCause::UsbTookBridge`] as the bridge serving
    /// another host, [`DisconnectCause::AwaitingPairing`] as an OS dialog to answer, and
    /// [`DisconnectCause::AwaitingReady`] as subscribed and waiting for the bridge to answer, not
    /// as faults.
    pub link_cause: Option<DisconnectCause>,
    /// The channel pool the bridge reports, which its planner cuts. `None` before its first
    /// `Status`.
    pub pool: Option<ChannelPool>,
    /// The planner and sparse node count the bridge reports. `None` before its first `Status`.
    pub planner: Option<PlanSettings>,
    /// What the bridge's planner is asked to scan. `None` before the bridge first says.
    pub scan: Option<ScanMode>,
    /// The run was started with Bluetooth
    /// ([`EngineConfig::start_bluetooth`](super::EngineConfig::start_bluetooth)). [`Self::scan`]
    /// cannot say so: it reads `Stopped` once the run has ended, and `Wifi` while a host source
    /// has the run's Bluetooth.
    pub scans_bluetooth: bool,
    /// The slot the bridge's planner gave the Bluetooth scan. `None` for no node, and before its
    /// first `Status`.
    pub ble_slot: Option<Slot>,
    /// Whether the bridge lets a phone link to it as a WardriveESP board, from its last `Status`.
    /// `None` before its first.
    pub wardrive_esp: Option<bool>,
    /// Whether the bridge logs to its microSD card, from its last `Status`. `None` before its
    /// first, and from a bridge with no card slot.
    pub sd_log: Option<bool>,
    /// The microSD card's bus clock the bridge runs, from its last `Status`. `None` before its
    /// first, and from a bridge with no card slot.
    pub sd_speed: Option<SdSpeed>,
    /// Channels of the pool no node can take, from the bridge's last plan. Empty before one.
    pub unreachable: ChannelSet,
    /// Every node, in slot order as the carrier lays them out, so the table holds still.
    pub nodes: Vec<NodeView>,
    /// Nodes heartbeating inside the topology timeout and on the bus. Can exceed
    /// [`Self::assignable`]: a node with no declared radio is alive but undrivable.
    pub alive: usize,
    /// How many the P4 deals a share to, as far as this host can tell.
    pub assignable: usize,
    /// Nodes heard inside the topology timeout whose heartbeat named an older major or minor than
    /// this build's. Never [`Self::alive`]: their heartbeats are not liveness.
    pub needs_update: usize,
    /// The same for a newer major or minor: the host is the one to update.
    pub host_behind: usize,
    /// The most recent node sightings, newest last: at most
    /// [`EngineConfig::tail_len`](super::EngineConfig::tail_len), so none by default.
    pub tail: Vec<TailEntry>,
    /// Distinct Wi-Fi BSSIDs this session, estimated to about 0.4% standard error
    /// ([`crate::distinct`]).
    pub unique_wifi_aps: u64,
    /// Distinct Wi-Fi BSSIDs by band, estimated at the same precision as [`Self::unique_wifi_aps`].
    pub unique_wifi_aps_by_band: WifiBandEstimates,
    /// Distinct BLE addresses seen this session, estimated the same way.
    pub unique_ble_aps: u64,
    /// Distinct cells heard this session, estimated the same way.
    pub unique_cells: u64,
    /// Wi-Fi sightings per entry of [`SCAN_CHANNELS`], indexed like the table. Index 13
    /// (channel 14) is never dealt and stays 0.
    pub wifi_by_channel: [u64; NUM_SCAN_CHANNELS as usize],
    /// Engine totals, the host sources' sightings included.
    pub counters: Counters,
    /// The receivers on the host beside the fleet, by id, with their own counts.
    pub sources: Vec<SourceView>,
    /// Store totals.
    pub store: StoreStats,
    /// The bridge's own last reported counters.
    pub bridge_status: Option<BridgeStatus>,
    /// Unix milliseconds the session began.
    pub started_at_ms: i64,
    /// Unix milliseconds this snapshot was taken.
    pub now_ms: i64,
    /// Where the host believes it is, resolved as of this snapshot.
    pub position: crate::position::Fix,
    /// What the GPS is doing, when one is read: a host receiver pinned with `--gps`, else the
    /// host's while it places the rows, else the bridge's receiver while it is sending sentences,
    /// else the host's unless its search found nothing, else the bridge's while a bridge is
    /// connected. [`GpsStatus::NoReceiver`] when neither end has a receiver. Separate from
    /// [`Self::position`]: "no fix" and "no receiver" look identical in a row but are different
    /// problems.
    ///
    /// With a platform's location feed in the chain, the bridge's receiver while it is sending
    /// sentences or has rejected a line, and otherwise `None`: the platform places the rows, so
    /// the receiver is a bonus and its absence is never a "no receiver".
    pub gps: Option<GpsView>,
    /// The platform's location feed, when the chain has one.
    pub platform: Option<PlatformView>,
    /// The SSIDs never captured, as text for the settings modal to edit.
    pub excluded_ssids: Vec<String>,
    /// The bridge GPS receiver's rate in force, in hertz, for the settings modal to edit
    /// ([`EngineConfig::gps_rate_hz`](super::EngineConfig::gps_rate_hz)).
    pub gps_rate_hz: u8,
    /// The bridge's last answer to [`Command::PowerCycle`](super::Command::PowerCycle), for the
    /// view to show once.
    pub power_answer: Option<PowerAnswer>,
    /// The bridge's last answer to [`Command::FormatSd`](super::Command::FormatSd), for the view
    /// to show once.
    pub sd_answer: Option<SdAnswer>,
    /// The run holds its scan for a GPS fix
    /// ([`EngineConfig::wait_for_fix`](super::EngineConfig::wait_for_fix)): the view shows its
    /// pop-up exactly while this holds.
    pub awaiting_fix: bool,
    /// The host's own health, from the latest host sample, its charge past 100 taken as unknown.
    /// Every field `None` before the first.
    pub host: Health,
    /// The bytes free on the disk holding the capture, from the latest host sample. `None` before
    /// the first, where it cannot be read, and for a watch.
    pub free_bytes: Option<u64>,
    /// Why the capture is ending itself, from the moment it asks. `None` for one still running, and
    /// for one somebody else ended.
    pub stopping: Option<StopReason>,
}

/// The platform's location feed as of one snapshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlatformView {
    /// The feed holds a fix run ([`FixFeed::fix_run`]).
    pub fresh: bool,
    /// When the held fix was taken, in Unix milliseconds, if one is held.
    pub last_fix_ms: Option<i64>,
    /// The held fix's reported accuracy, in meters.
    pub accuracy_m: Option<f64>,
    /// Why fixes stopped, until the next one is taken.
    pub loss: Option<FeedLoss>,
}

impl PlatformView {
    /// What `feed` holds as of `now_ms`.
    fn of(feed: &FixFeed, now_ms: i64) -> Self {
        let FeedAt { fix_run, last_fix_ms, accuracy_m, loss } = feed.at(now_ms);
        Self { fresh: fix_run.is_some(), last_fix_ms, accuracy_m, loss }
    }
}

/// The bridge's answer to a power-cycle. [`power_cycled_text`] words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerAnswer {
    /// Counts the answers this engine has had, from 1, so the view tells a new one from the last.
    pub id: u64,
    /// The slot the bridge answered for.
    pub slot: Slot,
    /// What carried the nodes as the answer arrived, which labels the slot.
    pub board: NodeBoard,
    /// What happened.
    pub outcome: PowerOutcome,
}

/// The bridge's answer to a format of its microSD card. [`sd_formatted_text`] words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SdAnswer {
    /// Counts the answers this engine has had, from 1, so the view tells a new one from the last.
    pub id: u64,
    /// What happened.
    pub outcome: SdFormatOutcome,
}

/// What the operator reads of a format's `outcome`.
#[must_use]
pub fn sd_formatted_text(outcome: SdFormatOutcome) -> String {
    match outcome {
        SdFormatOutcome::Done => "SD card formatted",
        SdFormatOutcome::NoCard => "no SD card to format",
        SdFormatOutcome::Busy => "the SD card is already being formatted",
        SdFormatOutcome::Failed => "the SD card format failed",
    }
    .to_owned()
}

/// Why a bridge with no carrier board cannot power-cycle a node, as the operator reads it.
pub const NO_CARRIER: &str = "this device has no node slots, so it cannot switch node power";

/// What the operator reads of `board`: how many nodes the device holds, `14-node device`, or
/// `no node slots`.
///
/// [`NodeBoard::name`] stays the store's and `sniff`'s word, `carrier-14`, which names the part.
#[must_use]
pub fn board_text(board: NodeBoard) -> String {
    if board.is_carrier() {
        format!("{}-node device", board.slot_count())
    } else {
        "no node slots".to_owned()
    }
}

/// What the operator reads of a power-cycle's `outcome` for `slot` on `board`.
#[must_use]
pub fn power_cycled_text(board: NodeBoard, slot: Slot, outcome: PowerOutcome) -> String {
    let name = board.label(slot);
    match outcome {
        PowerOutcome::Done => format!("{name} power-cycled"),
        PowerOutcome::NoCarrier => NO_CARRIER.to_owned(),
        // A device with no slots has none to name.
        PowerOutcome::NotDriven if !board.is_carrier() => NO_CARRIER.to_owned(),
        PowerOutcome::NotDriven => format!("{name} is not a slot on this {}", board_text(board)),
        PowerOutcome::Failed => {
            format!("{name} was not power-cycled: the device's node power switch did not answer")
        }
    }
}

/// What the operator reads of how restarting every node one after another went.
#[must_use]
pub const fn nodes_restarted_text(outcome: PowerOutcome) -> &'static str {
    match outcome {
        PowerOutcome::Done => "every node restarted, one after another",
        PowerOutcome::NoCarrier | PowerOutcome::NotDriven => NO_CARRIER,
        PowerOutcome::Failed => "the device's node power switch did not answer",
    }
}

/// What carries the nodes, as `bridge` announced it: no carrier before any bridge has.
pub(super) fn announced_board(bridge: Option<&BridgeInfo>) -> NodeBoard {
    bridge.map_or(NodeBoard::NoCarrier, |bridge| bridge.node_board)
}

impl Snapshot {
    /// What carries the nodes, as the bridge last announced it: no carrier before any has.
    #[must_use]
    pub fn node_board(&self) -> NodeBoard {
        announced_board(self.bridge.as_ref())
    }
}

/// The bridge's self-report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeStatus {
    /// Node records forwarded since boot.
    pub rx_count: u32,
    /// Frames the bridge's outbound ring dropped since boot. Mostly history: a bridge powered with
    /// nothing attached drops all it hears.
    pub dropped_tx: u32,
    /// Frames dropped since this host attached: data this capture lost.
    pub dropped_since_attach: u32,
    /// Bridge uptime.
    pub uptime_ms: u32,
    /// The carrier's lid fan, or `None` with no carrier.
    pub fan: Option<FanStats>,
    /// The microSD card, or `None` when the bridge has no card slot.
    pub sd: Option<SdStatus>,
    /// The Bluetooth host link: who the bridge serves, its bonds and pairing window, the central
    /// connected to its C6 and the C6's counters.
    pub bluetooth: BluetoothStatus,
    /// The bridge's own chips: the P4's die temperature, and the C6's latest health.
    pub health: BridgeHealth,
}

impl FleetEngine {
    /// The receiver the view reports on, which is the one positioning the rows when any is. A host
    /// receiver pinned with `--gps` first, as `wartui run` orders the chain; else the host's while
    /// it is read and places the rows, which it does under a bridge's receiver that talks with no
    /// fix when its tier stands down only for a fix
    /// ([`crate::position::StandDown::WhileAboveFixed`]); else the bridge's while a bridge is
    /// connected and its receiver is sending sentences, the rule `wartui run`'s search stands down
    /// by ([`crate::position::StandDown::WhileAboveTalks`]); else the host's, unless its search
    /// found nothing; else the bridge's while a bridge is connected, so a bridge-only run shows it
    /// connecting.
    ///
    /// The bridge's receiver shown silent reads [`GpsStatus::NoReceiver`] once the bridge says none
    /// answers its port, so the operator learns that neither end has one.
    ///
    /// With a platform's location feed in the chain, the bridge's receiver is shown only while a
    /// bridge is connected and the receiver talks or has rejected a line, and otherwise none is.
    /// The platform places the rows and most bridges have no receiver, so there the receiver is a
    /// bonus: its absence is never a "no receiver", and its silence never a "connecting". A
    /// receiver whose lines all fail is no absence: it is shown, so its rejects reach the view as
    /// they do on a desktop.
    fn shown_gps(&self, now_ms: i64) -> Option<GpsView> {
        let position = &self.config.position;
        let host = position.host_receiver();
        if let Some(pinned) = host.filter(|gps| gps.is_pinned()) {
            return Some(pinned.view());
        }
        if position.feed().is_some() {
            let bridge = position.bridge_receiver().filter(|_| self.bridge_connected())?;
            let talking = bridge.is_talking(now_ms);
            let view = bridge.view();
            return (talking || view.counters.rejected > 0).then_some(view);
        }
        let Some(bridge) = position.bridge_receiver().filter(|_| self.bridge_connected()) else {
            return host.map(Gps::view);
        };
        let placing = position.placing_receiver(now_ms);
        if let Some(host) = placing.filter(|gps| !gps.is_bridged() && !gps.is_suspended()) {
            return Some(host.view());
        }
        if bridge.is_talking(now_ms) {
            return Some(bridge.view());
        }
        let host = host.map(Gps::view).filter(|view| view.status != GpsStatus::NoReceiver);
        Some(host.unwrap_or_else(|| {
            let mut view = bridge.view();
            if self.bridge_lacks_gps {
                view.status = GpsStatus::NoReceiver;
            }
            view
        }))
    }

    /// Build the view the UI renders. Taken per tick, not per event, so an observation burst is not
    /// a redraw burst.
    #[must_use]
    pub fn snapshot(&self, now: Now, store: StoreStats) -> Snapshot {
        let nodes: Vec<NodeView> = self
            .nodes
            .values()
            .map(|state| {
                let share = self.share_at(state.slot);
                NodeView {
                    alive: self.is_alive(state, now),
                    on_bus: self.on_bus(state),
                    assignable: self.is_assignable(state, now),
                    adopted: share.is_some_and(|share| state.held_epoch == Some(share.epoch)),
                    starting: state.last_heartbeat.is_none()
                        && now.unix_ms.saturating_sub(state.first_seen_ms)
                            < 2 * i64::from(ASSIGNED_BEAT_MS),
                    share,
                    state: state.clone(),
                }
            })
            .collect();
        let alive = nodes.iter().filter(|n| n.alive).count();
        let assignable = nodes.iter().filter(|n| n.assignable).count();
        let undrivable = |wanted: Compat| {
            nodes
                .iter()
                .filter(|n| {
                    now.mono.duration_since(n.state.last_seen) < self.config.topology_timeout
                })
                .filter(|n| {
                    n.state.capabilities.map(|caps| caps.version.compat_with_host()) == Some(wanted)
                })
                .count()
        };
        let needs_update = undrivable(Compat::NodeBehind);
        let host_behind = undrivable(Compat::NodeAhead);
        Snapshot {
            bridge: self.bridge.clone(),
            incompatible: self.incompatible,
            link_up: self.link_up,
            link_error: self.link_error.clone(),
            link_cause: self.link_cause,
            pool: self.pool,
            planner: self.planner,
            scan: self.scan,
            scans_bluetooth: self.config.start_bluetooth,
            ble_slot: self.ble_slot,
            wardrive_esp: self.bridge_status.map(|status| status.bluetooth.wardrive_esp),
            sd_log: self.bridge_status.and_then(|status| status.sd).map(|sd| sd.log.on),
            sd_speed: self.bridge_status.and_then(|status| status.sd).map(|sd| sd.speed),
            unreachable: self
                .fleet
                .as_ref()
                .map_or(ChannelSet::empty(), |report| report.unreachable),
            nodes,
            alive,
            assignable,
            needs_update,
            host_behind,
            tail: self.tail.iter().cloned().collect(),
            unique_wifi_aps: self.heard.wifi.estimate(),
            unique_wifi_aps_by_band: WifiBandEstimates {
                ghz2_4: self.heard.wifi_2_4.estimate(),
                ghz5: self.heard.wifi_5.estimate(),
                ghz6: self.heard.wifi_6.estimate(),
            },
            unique_ble_aps: self.heard.ble.estimate(),
            unique_cells: self.heard.cells.estimate(),
            wifi_by_channel: self.heard.wifi_by_channel,
            counters: self.counters,
            sources: self.source_views(),
            store,
            bridge_status: self.bridge_status,
            started_at_ms: self.started_at_ms,
            now_ms: now.unix_ms,
            position: self.config.position.resolve(now.unix_ms),
            gps: self.shown_gps(now.unix_ms),
            platform: self.config.position.feed().map(|feed| PlatformView::of(feed, now.unix_ms)),
            excluded_ssids: self
                .config
                .excluded_ssids
                .iter()
                .map(|ssid| String::from_utf8_lossy(ssid).into_owned())
                .collect(),
            gps_rate_hz: self.config.gps_rate_hz,
            power_answer: self.power_answer,
            sd_answer: self.sd_answer,
            awaiting_fix: self.fix_wait.is_some(),
            host: self.host,
            free_bytes: self.free_bytes,
            stopping: self.stopping,
        }
    }

    /// Each host source as the view reads it.
    fn source_views(&self) -> Vec<SourceView> {
        self.sources
            .values()
            .map(|source| SourceView {
                id: source.info.id,
                kind: source.info.kind,
                radio: source.info.radio,
                name: source.info.name.clone(),
                state: source.state,
                recorded: source.recorded,
                deduplicated: source.deduplicated,
                excluded: source.excluded,
                dropped: source.feed_dropped,
                refused: source.feed_refused.saturating_add(source.refused),
                has_bluetooth: self.bluetooth_source == Some(source.info.id),
            })
            .collect()
    }

    /// Add a node's sighting, heard from `slot`, to [`Snapshot::tail`].
    pub(super) fn push_tail(&mut self, slot: Slot, observation: &Observation) {
        if self.config.tail_len == 0 {
            return;
        }
        while self.tail.len() >= self.config.tail_len {
            self.tail.pop_front();
        }
        self.tail.push_back(TailEntry {
            slot,
            rx_at_ms: observation.rx_at_ms,
            bssid: observation.bssid,
            ssid: ssid_text(&observation.ssid),
            security: observation.security,
            channel: observation.channel,
            rssi: observation.rssi,
            kind: observation.kind,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use wartui_bridge::{BridgeInfo, DisconnectCause, LinkEvent};
    use wartui_proto::bus::NodeBoard;
    use wartui_proto::link::{BridgeToHost, LogStr, LoopPhase, NO_GPS_RECEIVER};
    use wartui_proto::reset::ResetCause;

    use super::super::{EngineConfig, Event};
    use super::*;
    use crate::position::{DEFAULT_MAX_AGE, PositionChain, StandDown, Tier};

    /// An engine whose chain holds `host` and the bridge's receiver, connected to a bridge that
    /// has said no receiver answers its port.
    fn engine_without_bridge_receiver(host: &Gps, start: Instant) -> FleetEngine {
        let rule = StandDown::WhileAboveTalks;
        let mut engine = engine_with(&Gps::bridged(DEFAULT_MAX_AGE), host, rule, start);
        let message = LogStr::try_from(NO_GPS_RECEIVER).expect("the text fits a LogStr");
        let event = Event::Link(LinkEvent::Message(BridgeToHost::Error { message }));
        engine.handle(event, Now { mono: start, unix_ms: 0 });
        engine
    }

    /// An engine connected to a bridge, whose chain holds `bridge`, the bridge's receiver, above
    /// `host`, which stands down by `rule`.
    fn engine_with(bridge: &Gps, host: &Gps, rule: StandDown, start: Instant) -> FleetEngine {
        let tiers =
            vec![Tier::receiver(bridge.clone()), Tier::receiver(host.clone()).standing_down(rule)];
        let position = PositionChain::new(tiers, DEFAULT_MAX_AGE);
        let now = Now { mono: start, unix_ms: 0 };
        let mut engine = FleetEngine::new(EngineConfig { position, ..Default::default() }, now);
        let info = BridgeInfo {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
            fw_version: "0.1.0".to_owned(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 1_000,
            node_board: NodeBoard::NoCarrier,
            radio: None,
            image: None,
            version: wartui_proto::link::BRIDGE_VERSION,
            trial: wartui_proto::link::Trial::Settled,
        };
        engine.handle(Event::Link(LinkEvent::Connected(info)), now);
        engine
    }

    /// The receiver the engine's snapshot reports on, a second after `start`.
    fn shown(engine: &FleetEngine, start: Instant) -> GpsView {
        let now = Now { mono: start + Duration::from_secs(1), unix_ms: 1_000 };
        engine.snapshot(now, StoreStats::default()).gps.expect("a receiver")
    }

    #[test]
    fn engine_snapshot_shows_no_receiver_when_host_search_and_bridge_found_none() {
        let start = Instant::now();
        let host = Gps::detached();
        host.set_status(GpsStatus::NoReceiver);
        let gps = shown(&engine_without_bridge_receiver(&host, start), start);
        assert_eq!(gps.status, GpsStatus::NoReceiver);
        assert!(gps.via_bridge, "the host's search found nothing, so the device's is shown");
    }

    #[test]
    fn engine_snapshot_shows_host_status_when_host_is_scanning_and_bridge_found_none() {
        let start = Instant::now();
        let host = Gps::detached();
        let scanning = GpsStatus::Scanning { port: "/dev/ttyUSB0".to_owned(), baud: 9_600 };
        host.set_status(scanning.clone());
        let engine = engine_without_bridge_receiver(&host, start);
        assert_eq!(shown(&engine, start).status, scanning);
    }

    const GGA: &[u8] = b"$GPGGA,123519.00,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*69";
    const GGA_NO_FIX: &[u8] = b"$GPGGA,123520.00,4807.038,N,01131.000,E,0,00,,,M,,M,,*76";

    /// The receiver shown a second in, with the host's read until the bridge's holds a fix, once
    /// the bridge's has said `says` and the host's is as `host` leaves it, and whether the host's
    /// stood down.
    fn shown_filling_in(says: &[u8], host: impl FnOnce(&Gps)) -> (GpsView, bool) {
        let start = Instant::now();
        let (bridge, filler) = (Gps::bridged(DEFAULT_MAX_AGE), Gps::detached());
        let engine = engine_with(&bridge, &filler, StandDown::WhileAboveFixed, start);
        bridge.feed(says, 1_000);
        host(&filler);
        engine.position().stand_down(1_000, engine.bridge_connected());
        (shown(&engine, start), filler.is_suspended())
    }

    #[test]
    fn engine_snapshot_shows_host_receiver_when_it_places_rows_under_a_talking_bridge_receiver() {
        let (gps, suspended) = shown_filling_in(GGA_NO_FIX, |host| host.feed(GGA, 1_000));
        assert!(!gps.via_bridge && !suspended);
        assert_eq!(gps.status, GpsStatus::Fixed { satellites: Some(8) });
    }

    #[test]
    fn engine_snapshot_shows_bridge_receiver_when_it_talks_and_host_is_still_scanning() {
        let scanning = GpsStatus::Scanning { port: "/dev/ttyUSB0".to_owned(), baud: 9_600 };
        let (gps, suspended) = shown_filling_in(GGA_NO_FIX, |host| host.set_status(scanning));
        assert!(gps.via_bridge && !suspended);
        assert_eq!(gps.status, GpsStatus::Searching);
    }

    #[test]
    fn engine_snapshot_shows_bridge_receiver_when_it_holds_a_fix_above_the_hosts() {
        let (gps, suspended) = shown_filling_in(GGA, |host| host.feed(GGA, 1_000));
        assert!(gps.via_bridge && suspended);
    }

    #[test]
    fn engine_forgets_missing_bridge_receiver_when_bridge_disconnects() {
        let start = Instant::now();
        let mut engine = engine_without_bridge_receiver(&Gps::detached(), start);
        assert!(engine.bridge_lacks_gps);
        let now = Now { mono: start, unix_ms: 0 };
        let reason = "unplugged".to_owned();
        let cause = DisconnectCause::Other;
        engine.handle(Event::Link(LinkEvent::Disconnected { reason, cause }), now);
        assert!(!engine.bridge_lacks_gps);
    }
}
