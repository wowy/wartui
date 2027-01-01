//! What the engine hands to the store: plain owned data with no database types, so the engine stays
//! free of `rusqlite` and testable without it. The store turns these into rows. The engine decides
//! what is worth recording.
//!
//! [`ssid_text`] lives here, not beside either caller, because both read this module's bytes and
//! two copies drifted apart.

use std::time::Duration;

use wartui_proto::beacon::visible_ssid;
use wartui_proto::bus::{
    ListenChannel, NodeBoard, NodeBus, Recalibration, RecordKind, Security, Slot,
};
use wartui_proto::fan::FanStats;
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{
    BluetoothStatus, BridgeHealth, HostOwner, PowerOutcome, QueueStats, RadioLinkStats, SupplyStats,
};
use wartui_proto::mac::Mac;
use wartui_proto::plan::{ChannelPool, ChannelSet, PlanSettings};
use wartui_proto::reset::ResetCause;

use crate::cell::{CellId, OperatorName};
pub use crate::engine::DeafTier;
use crate::position::Fix;

/// Raw SSID bytes as text, for showing to a person or writing into a column parsed as text.
///
/// One rule for the tail and the export. [`visible_ssid`] strips a cloaked access point's padding
/// here as well as in the parser, so every path from bytes to text gets it. Each control character
/// left, NUL included, becomes U+FFFD, the character `from_utf8_lossy` gives invalid bytes. A
/// terminal and WiGLE's parser have no use for one, and an escape drives the terminal. The store
/// keeps whatever arrived.
#[must_use]
pub fn ssid_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(visible_ssid(bytes));
    if text.contains(char::is_control) {
        text.chars().map(|c| if c.is_control() { '\u{FFFD}' } else { c }).collect()
    } else {
        text.into_owned()
    }
}

/// A heartbeat from a slot, naming the board that sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSeen {
    /// The node-bus slot the heartbeat came from.
    pub slot: Slot,
    /// The board's full six-byte MAC, as its heartbeat named it. A shorter suffix collides in a
    /// large enough fleet and merges two boards' data.
    pub mac: Mac,
    /// Unix milliseconds when this host first heard from the slot holding this board.
    pub first_seen_ms: i64,
    /// Unix milliseconds of this heartbeat.
    pub last_seen_ms: i64,
    /// The capability token from this heartbeat, verbatim.
    ///
    /// Kept as wire text, so a capture says what a node claimed to be even in a version this build
    /// cannot parse. It is the only stored trace of a board on another major or minor, which
    /// writes no `heartbeat` row.
    pub capabilities: String,
}

/// A node completed a sweep and announced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heartbeat {
    /// Which node.
    pub node_mac: Mac,
    /// Unix milliseconds of receipt.
    pub rx_at_ms: i64,
    /// The node's own counter, monotonic from its boot.
    pub counter: u32,
    /// The assignment epoch the node says it holds, 0 for none, as the heartbeat carried it,
    /// replay included.
    pub epoch: u8,
    /// The node-bus slot it came from.
    pub slot: Slot,
    /// Access points the node's full pending buffer turned away since boot, once per dwell each.
    pub wifi_refused: u16,
    /// Advertisers the node's full pending buffer turned away since boot, once per scan each.
    pub ble_refused: u16,
    /// Why the node is running this boot; the same on every heartbeat of a boot.
    pub reset_cause: ResetCause,
    /// The node chip's 3.3 V rail in millivolts, `None` when the read failed.
    pub vdd_mv: Option<u16>,
    /// The node's die temperature in whole degrees Celsius, `None` when the read failed.
    pub die_temp_c: Option<i16>,
    /// Bytes free in the node's heap.
    pub heap_free: u32,
    /// Bytes in use in the node's heap; with `heap_free`, the heap's size.
    pub heap_used: u32,
    /// The most bytes in use in the node's heap since its boot.
    pub heap_high_water: u32,
    /// The node's own bus counters since its boot, as the heartbeat carried them.
    pub bus: NodeBus,
    /// Whether it arrived live rather than replayed from the bridge's backlog.
    pub live: bool,
}

/// One status reply from the bridge, as sent. Counters are the bridge's since boot, so a reboot
/// shows as values falling. The engine's since-attach figure is not recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeStatusSeen {
    /// Unix milliseconds of receipt.
    pub rx_at_ms: i64,
    /// Node records it has forwarded since its boot.
    pub rx_count: u32,
    /// Frames its outbound ring dropped on the way to the host since its boot.
    pub dropped_tx: u32,
    /// Milliseconds since its boot.
    pub uptime_ms: u32,
    /// Node records this host had read off the link when the reply arrived (`Counters::frames`).
    /// Between two rows, the `rx_count` difference less this one's is link loss plus `dropped_tx`,
    /// give or take records still queued in the bridge, which the reply overtakes.
    pub host_frames: u64,
    /// Node records too long to forward that it dropped since its boot. Not in `rx_count`.
    pub rx_oversize: u32,
    /// Its queues' capacity, high-water mark and drops since its boot.
    pub queues: QueueStats,
    /// Its radio link's counters since its boot.
    pub radio_link: RadioLinkStats,
    /// Line errors on the P4's host UART since its boot: bytes from this host lost or corrupted.
    pub host_uart_errors: u32,
    /// Its lid fan: the duty in force and the last tach reading. `None` with no carrier.
    pub fan: Option<FanStats>,
    /// Its node supply as the P4 takes it to be: losses since its boot, when the last began and
    /// ended on `uptime_ms`'s clock, and whether it is out. `None` with no carrier, or with node
    /// power out of reach.
    pub supply: Option<SupplyStats>,
    /// The slots it counted present, bit n for `Slot` byte n.
    pub slots_present: u32,
    /// Its Bluetooth host link: who held the host queue, the bonds and pairing window, the
    /// connected central and the C6's counters since the C6 booted.
    pub bluetooth: BluetoothStatus,
    /// Its own chips: the P4's die temperature, and the C6's latest health.
    pub health: BridgeHealth,
}

/// The host's own state, sampled every few seconds and at shutdown.
///
/// Counts run from the engine's start, so two rows are read as a difference. Peaks are the largest
/// since the previous row, so rows show *when* the host struggled. A row lost to a full queue costs
/// only that window's peaks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostStatus {
    /// Unix milliseconds of the sample.
    pub at_ms: i64,
    /// `Counters::frames`: node records read off the link.
    pub frames: u64,
    /// `Counters::duplicate_batches`: copies of a batch dropped rather than stored.
    pub duplicate_batches: u64,
    /// `Counters::garbled`: USB frames that failed their checksum while the link was up.
    pub garbled: u64,
    /// `Counters::undecodable`.
    pub undecodable: u64,
    /// `Counters::incompatible`.
    pub incompatible: u64,
    /// The furthest behind the bridge this host fell since the previous row, in microseconds. Only
    /// lags measured from arriving frames count, not the assumption made on connecting.
    pub lag_peak_us: u64,
    /// Rows the store has written.
    pub store_written: u64,
    /// Rows the store has lost, to a full queue or a failed batch ([`StoreStats::lost`]).
    ///
    /// [`StoreStats::lost`]: crate::engine::StoreStats::lost
    pub store_dropped: u64,
    /// The deepest the store's queue got since the previous row.
    pub store_queue_peak: u64,
    /// The slowest batch since the previous row, statements and commit together, in microseconds.
    pub store_commit_peak_us: u64,
    /// The Raspberry Pi firmware's throttle word, `None` off a Pi ([`crate::health`] has its bits).
    pub throttled: Option<u32>,
    /// The host's temperature in thousandths of a degree Celsius ([`crate::health::Health`] says
    /// which sensor), or `None` when unreadable.
    pub soc_temp_mc: Option<i32>,
    /// Battery voltage in millivolts, or `None` when the host has no battery fuel gauge.
    pub battery_mv: Option<i32>,
    /// Battery current in milliamps, positive while charging, `None` as for `battery_mv`.
    pub battery_ma: Option<i32>,
    /// The battery's charge in percent, 0–100, `None` as for `battery_mv`.
    pub battery_pct: Option<u8>,
}

/// A run of batches missing from one slot's sequence, found when the next batch arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchGap {
    /// The node-bus slot the batches came from.
    pub slot: Slot,
    /// Unix milliseconds the batch after the gap arrived, not when the lost ones were sent.
    pub rx_at_ms: i64,
    /// The `seq` of the last batch before the gap.
    pub after_seq: u16,
    /// The `seq` of the batch that revealed it.
    pub seq: u16,
    /// Batches missing between the two: `seq - after_seq - 1` modulo 2^16, from 1 to 1023.
    pub lost: u16,
}

/// The text of a node's last panic, as the node sent it once after the reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodePanic {
    /// Which node, by the MAC its record carries.
    pub node_mac: Mac,
    /// Unix milliseconds of receipt.
    pub rx_at_ms: i64,
    /// The node-bus slot it came from.
    pub slot: Slot,
    /// Why the node's next boot started, from its latest heartbeat. `None` before one.
    pub reset_cause: Option<ResetCause>,
    /// The panic's `{file}:{line}:{column}: {message}`.
    pub message: String,
}

/// What a node's radio received on each channel since its last heartbeat, as the node sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listen {
    /// Which node, by the MAC its record carries.
    pub node_mac: Mac,
    /// Unix milliseconds of receipt.
    pub rx_at_ms: i64,
    /// The node-bus slot it came from.
    pub slot: Slot,
    /// One entry per channel the node dwelt on, in scan-table order.
    pub channels: Vec<ListenChannel>,
}

/// A channel a node was judged deaf on, once per pair in a node's life (`engine/deaf.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeafPair {
    /// Unix milliseconds of the `Listen` that settled it.
    pub rx_at_ms: i64,
    /// The node-bus slot it came from.
    pub slot: Slot,
    /// Which node, by the MAC its record carries.
    pub node_mac: Mac,
    /// The channel number.
    pub channel: u8,
    /// Dwells in the window that settled it, counted while the device moved.
    pub dwells: u32,
    /// Frames in that window, counted while the device moved.
    pub frames: u64,
    /// That window's weakest frame's RSSI, in dBm, moving or not.
    pub weakest_rssi: Option<i8>,
    /// The tier that window's counts reached.
    pub tier: DeafTier,
    /// What the engine did about it in the same moment.
    pub action: DeafAction,
}

/// What the engine did about a deaf pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeafAction {
    /// It asked, or will ask, the node to calibrate its receiver again.
    Calibrate,
    /// It asks for nothing: the node's one try is used, the run keeps deaf nodes, or the scan or
    /// the link was not there.
    None,
}

impl DeafAction {
    /// The word the store keeps.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Calibrate => "calibrate",
            Self::None => "none",
        }
    }
}

/// The bridge's answer to a power-cycle of one node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerCycled {
    /// Unix milliseconds of receipt.
    pub rx_at_ms: i64,
    /// The slot it answered for.
    pub slot: Slot,
    /// What happened.
    pub outcome: PowerOutcome,
}

/// A node's answer to a request to calibrate its receiver again, the bridge's after a boot or the
/// run's to a deaf node, or why the run's request got none (`engine/deaf.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Calibration {
    /// Unix milliseconds of the answer, or of when the engine gave up on one.
    pub rx_at_ms: i64,
    /// The node-bus slot asked.
    pub slot: Slot,
    /// Which node, by its MAC.
    pub node_mac: Mac,
    /// What came of it.
    pub outcome: CalibrationOutcome,
    /// How long the calibration took, in milliseconds. `None` unless the node attempted one.
    pub took_ms: Option<u16>,
}

/// What came of a request to calibrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationOutcome {
    /// The node's receiver calibrated.
    Calibrated,
    /// The node tried, and its receiver did not calibrate.
    NotCalibrated,
    /// The node's radio is off.
    RadioOff,
    /// The node was taking an update.
    Updating,
    /// The bridge could not deliver the request.
    Undelivered,
    /// Nothing answered in time.
    NoAnswer,
    /// The link changed before the answer.
    LinkLost,
    /// The node restarted before it answered.
    Restarted,
}

impl CalibrationOutcome {
    /// The word the store keeps.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Calibrated => "calibrated",
            Self::NotCalibrated => "not_calibrated",
            Self::RadioOff => "radio_off",
            Self::Updating => "updating",
            Self::Undelivered => "undelivered",
            Self::NoAnswer => "no_answer",
            Self::LinkLost => "link_lost",
            Self::Restarted => "restarted",
        }
    }
}

impl From<Recalibration> for CalibrationOutcome {
    fn from(result: Recalibration) -> Self {
        match result {
            Recalibration::Calibrated => Self::Calibrated,
            Recalibration::NotCalibrated => Self::NotCalibrated,
            Recalibration::RadioOff => Self::RadioOff,
            Recalibration::Updating => Self::Updating,
        }
    }
}

/// Names a `source` row: who heard a sighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(pub u32);

impl SourceId {
    /// The fleet's row, which a capture with a device has from its first connection.
    pub const FLEET: Self = Self(1);
}

/// Who a source is, as `source.kind` stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// The device's nodes.
    Fleet,
    /// The WiFi Pineapple Pager's own radios.
    Pager,
    /// A phone's radios.
    Phone,
    /// A simulated receiver.
    Sim,
}

impl SourceKind {
    /// The `source.kind` token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fleet => "fleet",
            Self::Pager => "pager",
            Self::Phone => "phone",
            Self::Sim => "sim",
        }
    }

    /// The kind a `source.kind` token names, or `None` for a token this build does not write.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::Fleet, Self::Pager, Self::Phone, Self::Sim]
            .into_iter()
            .find(|kind| kind.as_str() == token)
    }
}

/// What a source hears with, as `source.radio` stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRadio {
    /// Wi-Fi.
    Wifi,
    /// Bluetooth.
    Bluetooth,
    /// A cellular radio, which hears cell towers.
    Cellular,
}

impl SourceRadio {
    /// The `source.radio` token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Cellular => "cellular",
        }
    }

    /// The radio a `source.radio` token names, or `None` for a token this build does not write.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::Wifi, Self::Bluetooth, Self::Cellular]
            .into_iter()
            .find(|radio| radio.as_str() == token)
    }
}

/// A source the capture heard from. The fleet's is sent at each connect, and a later one for the
/// same id leaves the first row, `first_seen` included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSeen {
    /// The row's key, which each of its sightings names.
    pub id: SourceId,
    /// Who it is.
    pub kind: SourceKind,
    /// What it hears with. `None` for the fleet, whose nodes do both.
    pub radio: Option<SourceRadio>,
    /// What the source calls itself, such as the interface or the phone's model.
    pub name: String,
    /// What it reported it can do, as text.
    pub capabilities: String,
    /// Unix milliseconds when the capture first heard from it.
    pub at_ms: i64,
}

/// Where a sighting came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A node, by the node-bus slot its batch came from. Its source is [`SourceId::FLEET`].
    Node(Slot),
    /// A receiver on the host.
    Host(SourceId),
}

impl Origin {
    /// The `source` row the sighting names.
    #[must_use]
    pub const fn source(self) -> SourceId {
        match self {
            Self::Node(_) => SourceId::FLEET,
            Self::Host(id) => id,
        }
    }

    /// The node's slot, or `None` for a host source.
    #[must_use]
    pub const fn slot(self) -> Option<Slot> {
        match self {
            Self::Node(slot) => Some(slot),
            Self::Host(_) => None,
        }
    }
}

/// One network or advertiser a source reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    /// Unix milliseconds: when the engine took a node's, and when a host source heard its own.
    pub rx_at_ms: i64,
    /// Who heard it: a node by its slot, or a host source.
    pub origin: Origin,
    /// The observed BSSID, six raw bytes.
    pub bssid: [u8; 6],
    /// Raw SSID bytes, or a BLE advertiser's name, empty when it sent none. Either is whatever was
    /// on the air, so UTF-8 here would lose the original. [`ssid_text`] turns it into text.
    pub ssid: Vec<u8>,
    /// What its security amounts to. The store writes the `AuthMode` token its `Display` gives.
    pub security: Security,
    /// Channel number, or 0 for BLE.
    pub channel: u16,
    /// The center frequency a Wi-Fi sighting was heard on, in MHz. `None` for BLE, and for a node
    /// channel outside the scan table: a channel number alone names no band.
    pub freq_mhz: Option<u16>,
    /// Signal strength as the source measured it.
    pub rssi: i16,
    /// Wi-Fi or BLE.
    pub kind: RecordKind,
    /// The roaming consortium element's body, verbatim. `None` for BLE, and for the Wi-Fi without
    /// one, which is most.
    pub rcoi: Option<Vec<u8>>,
    /// The Bluetooth SIG company identifier from a BLE advertiser's manufacturer data. `None` for
    /// Wi-Fi, and for the many advertisers that send none.
    pub mfgr_id: Option<u16>,
    /// Where the host believed it was at [`Self::rx_at_ms`].
    pub fix: Fix,
    /// This record's own bytes, without the batch header, which a re-parse does not need. A couple
    /// of dozen bytes a row, and the reason a decoder fix can reach history, not only what arrives
    /// later. `--record-raw` keeps whole records as [`RawFrame`]s. `None` for a host source,
    /// whose bytes wartui's decoder cannot read again.
    pub raw_body: Option<Vec<u8>>,
}

/// One cell a host source reported. Its `Debug` names no cell and no operator ([`crate::cell`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CellObservation {
    /// Unix milliseconds when the source heard it.
    pub rx_at_ms: i64,
    /// The host source that heard it. A node has no cellular radio.
    pub source: SourceId,
    /// Which cell it is.
    pub cell: CellId,
    /// The channel number: the ARFCN, UARFCN, EARFCN or NRARFCN by the cell's technology. `None`
    /// when unknown.
    pub arfcn: Option<u32>,
    /// The name of the cell's operator. `None` when unknown.
    pub operator: Option<OperatorName>,
    /// Signal strength in dBm. Each technology measures its own.
    pub dbm: i16,
    /// Where the host believed it was at [`Self::rx_at_ms`].
    pub fix: Fix,
}

/// A node record exactly as it arrived, kept only when `--record-raw` is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    /// Unix milliseconds of receipt.
    pub rx_at_ms: i64,
    /// The node-bus slot it came from.
    pub slot: Slot,
    /// Its record type, a `bus::UpType` byte.
    pub kind: u8,
    /// The undecoded body.
    pub bytes: Vec<u8>,
}

/// The link a host reaches its bridge over, or that the capture has no device, as `capture.link`
/// stores it. Its tokens are its [`HostOwner`]'s, so `capture.link` and `bridge_bluetooth.owner`
/// compare equal for the same host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostLink {
    /// The board's CH343, over USB.
    Usb,
    /// The board's C6, over Bluetooth.
    Bluetooth,
    /// No device: the capture takes sightings from the host's own sources alone
    /// (`docs/sources.md` § "A capture with no device"). Apart from an absent link, which is the
    /// simulator's.
    None,
}

impl HostLink {
    /// The owner of the P4's host queue while this link's host holds it. With no device there is
    /// no queue, so nobody owns one.
    #[must_use]
    pub const fn owner(self) -> HostOwner {
        match self {
            Self::Usb => HostOwner::Usb,
            Self::Bluetooth => HostOwner::Bluetooth,
            Self::None => HostOwner::None,
        }
    }

    /// The `capture.link` token: [`HostOwner::name`].
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.owner().name()
    }

    /// The link a `capture.link` token names, or `None` for a token [`Self::name`] never writes.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Usb, Self::Bluetooth, Self::None].into_iter().find(|link| link.name() == name)
    }
}

/// Which bridge this capture came through. Separate from [`crate::store::CaptureInfo`] because a
/// capture is created before any bridge announces itself, and one that never finds a dongle still
/// gets a capture row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeSeen {
    /// The bridge's MAC: its C6's, which names the bridge.
    pub mac: Mac,
    /// Its firmware version.
    pub fw_version: String,
    /// What carries its nodes, which maps the stored bus slots to the silk names.
    pub node_board: NodeBoard,
}

/// One slot's share as a P4 `Fleet` report gives it, written when it differs from the share the
/// previous report gave that slot. The host sends no assignment and sees no delivery: this is what
/// the P4 said it gave, and a heartbeat's epoch says whether the node took it. It names no node:
/// the report comes ahead of the heartbeats that would say who sits in the slot, so the node is
/// the one whose heartbeat from the slot carries the epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareChange {
    /// Unix milliseconds the report was read.
    pub rx_at_ms: i64,
    /// The node-bus slot the share is for.
    pub slot: Slot,
    /// The epoch the share's assignment carries, 0 for a share withdrawn.
    pub epoch: u8,
    /// Which `SCAN_CHANNELS` indices the share names, empty for one withdrawn.
    pub channels: ChannelSet,
    /// Whether the share is the Bluetooth scan.
    pub ble: bool,
}

impl ShareChange {
    /// The row for a slot whose share left the report: epoch 0, no channels, no Bluetooth.
    #[must_use]
    pub const fn withdrawn(rx_at_ms: i64, slot: Slot) -> Self {
        Self { rx_at_ms, slot, epoch: 0, channels: ChannelSet::empty(), ble: false }
    }
}

/// Host settings that affect capture interpretation, not proof that a radio adopted them.
///
/// Kept separately from shares: the pool and the mode can change before any node holds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureSettings {
    /// Pool the planner partitions, as the bridge reports it. `None` before its first `Status`.
    pub pool: Option<ChannelPool>,
    /// The planner and sparse node count the bridge deals with, as it reports them. `None` before
    /// its first `Status`.
    pub planner: Option<PlanSettings>,
    /// The mode the bridge's planner scans in, as its last `Status` or `Fleet` report gave it.
    /// `None` before the first.
    pub mode: Option<ScanMode>,
    /// Whether undecoded node records are retained.
    pub record_raw: bool,
    /// Whether the position chain has a GPS receiver.
    pub gps: bool,
    /// Fix arrival-age limit, independent of receiver timestamps.
    pub gps_max_age: Duration,
    /// Slot the bridge's planner gave the Bluetooth scan, as its last `Status` reported it. `None`
    /// for no node, and before its first `Status`.
    pub ble_slot: Option<Slot>,
    /// The board whose heartbeat last came from [`Self::ble_slot`]. `None` before one.
    pub ble_node: Option<Mac>,
}

/// Anything the engine or runtime wants written down.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    /// Append applied host settings. Sequence is arrival order even if the wall clock steps back.
    CaptureSettings { sequence: u64, at_ms: i64, settings: CaptureSettings },
    /// Record which bridge this capture is running through.
    Bridge(BridgeSeen),
    /// Record a source the capture heard from. The row keeps the first per id.
    Source(SourceSeen),
    /// Insert or refresh the row of the board in a slot.
    Node(NodeSeen),
    /// Append a heartbeat.
    Heartbeat(Heartbeat),
    /// Append an observation.
    Observation(Observation),
    /// Append a cell sighting.
    Cell(CellObservation),
    /// Append an undecoded node record.
    Raw(RawFrame),
    /// Append a slot's share changing in the bridge's `Fleet` reports.
    Share(ShareChange),
    /// Append a bridge status reply.
    BridgeStatus(BridgeStatusSeen),
    /// Append a gap in a node's batch sequence.
    BatchGap(BatchGap),
    /// Append a node's last panic.
    NodePanic(NodePanic),
    /// Append what a node received on each channel.
    Listen(Listen),
    /// Append a channel a node was judged deaf on.
    DeafPair(DeafPair),
    /// Append the bridge's answer to a power-cycle.
    PowerCycle(PowerCycled),
    /// Append a node's answer to a request that it calibrate again, or why the run's got none.
    Calibration(Calibration),
    /// Append a sample of the host's own state.
    HostStatus(HostStatus),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellTech;

    #[test]
    fn cell_record_prints_no_identity_when_debugged() {
        // A log line that prints a record, or a batch of them, must not say where the operator was.
        let cell = CellId::new(CellTech::Lte, "001", "01", 12_345, 6_789_012).expect("full");
        let record = Record::Cell(CellObservation {
            rx_at_ms: 0,
            source: SourceId(2),
            cell,
            arfcn: None,
            operator: OperatorName::new("Example Mobile"),
            dbm: -95,
            fix: Fix::none(),
        });
        for text in [format!("{record:?}"), format!("{record:#?}"), format!("{cell:?}")] {
            for part in ["001", "01", "12345", "6789012", "Example"] {
                assert!(!text.contains(part), "{part} in {text}");
            }
        }
    }

    #[test]
    fn source_radio_parses_every_token_when_written() {
        for radio in [SourceRadio::Wifi, SourceRadio::Bluetooth, SourceRadio::Cellular] {
            assert_eq!(SourceRadio::parse(radio.as_str()), Some(radio));
        }
    }

    #[test]
    fn ssid_text_strips_padding_when_ssid_cloaked() {
        assert_eq!(ssid_text(&[0u8; 8]), "");
        assert_eq!(ssid_text(b"Home\0\0\0"), "Home");
        assert_eq!(ssid_text(b""), "");
        assert_eq!(ssid_text(b"plain"), "plain");
    }

    #[test]
    fn ssid_text_replaces_control_characters_when_interior() {
        // The trim leaves interior control characters, so this is the last guard before WiGLE's
        // parser and the terminal.
        assert_eq!(ssid_text(b"a\0b"), "a\u{FFFD}b");
        assert_eq!(ssid_text(&[0x04, 0x00, 0x01]), "\u{FFFD}\u{FFFD}\u{FFFD}");
        assert_eq!(ssid_text(b"a\x1b[2Jb"), "a\u{FFFD}[2Jb");
        assert_eq!(ssid_text(b"a\nb\x7f"), "a\u{FFFD}b\u{FFFD}");
        assert_eq!(ssid_text(&[b'a', 0xC2, 0x9B, b'b']), "a\u{FFFD}b");
    }

    #[test]
    fn ssid_text_keeps_text_when_printable() {
        // Non-control Unicode passes through unchanged.
        assert_eq!(ssid_text("café ☕".as_bytes()), "café ☕");
    }
}
