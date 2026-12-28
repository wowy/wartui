//! A simulated fleet, so the engine and the TUI can be built without hardware.
//!
//! The fake nodes behave the way the real firmware does, including the inconvenient
//! parts — idling until told what to scan, heartbeating on a timer independent of
//! how often they sweep, scanning Bluetooth and nothing else when that is the
//! node's job, adopting only on a differing epoch, and suppressing an address through
//! the same dedup ring the firmware links for its chip, on node time scaled by
//! [`SimConfig::speed`].
//! That last one matters most: it is why a real fleet's observation stream thins to a
//! trickle after the first pass, and a simulator that streamed endlessly would teach
//! the wrong lesson. Simulated signal is fixed per network, so only the refresh ever
//! re-reports one here.
//!
//! The bridge's microsecond clock is tokio's, so a paused test holds still the clock
//! latency and uptime are measured on, as it does node time. [`SimConfig::speed`]
//! does not scale it: it is the bridge's clock, not a node's.
//!
//! Node `i` sits in node-bus slot `i` (`A1` up, then `B1`), on a fourteen-node carrier, so the
//! view names it by the silk, `N1` up. The bridge answers each `ToNode` with `Delivered` once
//! the node has it, or `Undelivered` for a slot with no node.
//!
//! The bridge plans the fleet as the P4 does, with the same [`Fleet`] core. Every record a node
//! sends reaches the host through the bridge, which gives each heartbeat to the core on the way,
//! and the core's `Assign` and `Stop` reach a node as a `ToNode` does, its outcome going back to
//! the core. A full inbox is `QueueFull`, as a full downlink is on the P4, so the bridge never
//! waits on a node for its own records. It boots stopped, takes `StartScan` and `StopScan`, and
//! reports the plan in a `Fleet` frame on every change, after each `Status` and when the host
//! attaches. The core runs on the bridge's clock, which [`SimConfig::speed`] does not scale. A
//! report is sent before any record the core reads after it, so a host reads a plan ahead of the
//! heartbeats that show nodes taking it. A `PowerCycle` restarts the node in that slot, which is
//! answered `Done` at once, stays dark for the carrier's [`POWER_OFF`], and heartbeats again from a
//! fresh boot, still on trial if it was. A `RestartNodes` does the same to every node at once,
//! where the P4 powers them again 100 ms apart.
//! `Status` reports every node's slot present from the start, and a slot absent through that hold,
//! when a record for it is answered `NoNode` as on the P4.
//!
//! After any node's boot the bridge has it calibrate its receiver again, one node at a time, as the
//! P4 does, with the same [`Calibrator`] core. It runs on node time, which [`SimConfig::speed`]
//! scales, so a fast fleet is not still waiting for its quiet time as its first sweeps end.
//!
//! A node sends a `Listen` after each heartbeat it sends while sweeping, for the channels it dwelt
//! on since the last, as the firmware does: every dwell hears the channel's networks and a few
//! frames more, the weakest at [`HEARD_FLOOR`]. A node asked to calibrate its receiver again
//! answers as the firmware does, [`CALIBRATION_MS`] for a calibration. [`SimConfig::deaf`] makes
//! one node deaf on one channel, from the start or once it has dwelt there
//! [`SimDeaf::after_dwells`] times: it hears nothing there weaker than [`DEAF_FLOOR`], in its
//! sightings and its `Listen` alike, until it has calibrated for the host more times than
//! [`SimDeaf::stays_through`]. The bridge's own calibration after a boot leaves it deaf, since the
//! host's request is for a node that one did not cure, and a power-cycle changes nothing. A
//! near-total deaf node hears one frame there in [`NEAR_TOTAL_DWELLS`] dwells, at [`DEAF_FLOOR`],
//! and no network, which only the engine's quiet tier judges.
//!
//! A node takes updates with the receiver the firmware links, into a slot held in memory,
//! and follows the firmware's rules around it: it listens continuously in update mode,
//! reboots into a verified image on trial, and confirms it on the first record from the
//! bridge it reads. [`SimConfig::lossy_node`] and
//! [`SimConfig::rejecting_node`] are the failures an update has to survive or report.
//!
//! The bridge keeps the P4's node image cache, the same [`NodeImageCache`] over memory: a
//! `CacheImage` upload fills it, and a `ToNodeChunk` is built from the verified image with the
//! same [`cache_chunk_body`], then routed as a `ToNode` is, loss model included. Until an upload
//! verifies, and from the next `Begin` on, a chunk command is answered `NoImage`.
//!
//! Its board is a carrier, so it has a lid fan: a `SetFan` sets the duty `Status` reports, with a
//! speed made up from it. A `SetPool` sets the pool the core cuts, which starts at
//! [`SimConfig::pool`], and a `SetPlanner` the planner it deals with, which starts at
//! [`SimConfig::planner`]. A `SetWardriveEsp` sets the setting `Status` reports, off at the start;
//! no phone links. It has no flash, so all four last the simulator's life, its reboot included, and
//! the duty starts at full. Its node supply never fails, so `Status` reports
//! none lost. It holds no Bluetooth bond: an `OpenPairing` opens its pairing window for
//! [`PAIR_WINDOW_SECS`], which `Status` counts down, and a `ClearBonds` has nothing to clear.
//!
//! Its microSD slot holds a 32 GB card with no FAT32 volume. A `FormatSd` shows it formatting
//! for [`SD_FORMAT`], about as long as a real card takes, then ready with the free space
//! [`format::plan`] gives and an `SdFormatted { Done }`. A `FormatSd` while one runs is `Busy`,
//! and a format empties the log. Its log is on at the start, and a `SetSdLog` sets it: off closes
//! the open file. While the log is on and the card ready, a file is open and `Status` names it,
//! numbered one past the highest on the card as the P4's writer numbers it. Each file holds a short
//! real log, an `Opened` and [`SD_LOG_LINES`] lines in the P4's records, so `wartui sd-log` reads
//! a pulled copy. `ListSdFiles`, `ReadSdFile` and `DeleteSdFile` are answered from those files,
//! and refused as the P4 refuses them: while the card holds no volume or formats, and a read that
//! asks for no bytes or more than one transfer. Deleting the open file opens the next at once. Its
//! speed is 8 MHz at the start, and a `SetSdSpeed` sets it. No block is written: the card is its
//! state and its files, in memory for the simulator's life.
//!
//! **It takes an update of its own image only when asked** ([`SimConfig::bridge_update`]). Without
//! one it refuses every `Begin`, as a P4 with no second app slot does, and its `Ready` names no
//! image. With one, its `Ready` names the image it runs, and it takes the image into a slot sized
//! as the P4's, with the receiver the P4 links. On `Install` of a verified image it reboots into
//! what [`SimBoot`] says: a new life announced from uptime 0, the scan stopped, and its
//! announcement said again. It reads no version out of an image, so the image sent boots at
//! [`BRIDGE_VERSION`], the version this tree's tests send, on trial until the next host frame. A
//! rollback boots the old image at [`SimConfig::bridge_version`].
//!
//! **A bridge on another major announces itself incompatible**: `LinkEvent::Incompatible`, the
//! link's send rule set from its core, and nothing behind it, so no node's record reaches the host.
//! It answers an `Identify` the same way, and takes the frozen messages alone, until an update
//! boots it compatible.
//!
//! [`WireSim`] is the same bridge reached by bytes, as a central reaches a real one over
//! Bluetooth (`sim/wire.rs`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::mpsc;
use wartui_proto::bus::{
    Assign, Board, Capabilities, DieTemp, DownMsg, DownType, Heartbeat, LISTEN_MAX, MAX_SLOTS,
    NODE_VERSION, NodeBoard, NodeBus, Recalibrated, Recalibration, RecordKind, Security,
    SightingBatchWriter, SightingMsg, Slot, UPDATE_CHUNK_MAX, UpType, UpdateState, UpdateStatus,
    Vdd, Version,
};
use wartui_proto::calibrate::{Ask, Calibrator};
use wartui_proto::dedup::{DEDUP_RSSI_GAIN_BLE_DB, DEDUP_RSSI_GAIN_WIFI_DB, DedupRing};
use wartui_proto::fan::{FanDuty, FanStats};
use wartui_proto::fleet::{Fleet, Report, SlotMsg, ToSlot};
use wartui_proto::hci::BleTrailer;
use wartui_proto::link::{
    BRIDGE_VERSION, BluetoothStatus, BridgeHealth, BridgeToHost, FromNodeBody, HostOwner,
    HostToBridge, LogStr, LoopPhase, NO_GPS_RECEIVER, NodeImageCache, PAIR_WINDOW_SECS, PairWindow,
    PowerOutcome, RadioInfo, RadioLinkStats, SD_DATA_MAX, SD_FILES_MAX, SD_READ_MAX, SdDataBytes,
    SdFile, SdFileOutcome, SdFormatOutcome, SdLog, SdLogState, SdState, SdStatus, ShortStr,
    Standing, SupplyStats, Trial, UPDATE_STATUS_MAX, Undelivered, UpdateStatusBytes,
    cache_chunk_body,
};
use wartui_proto::mac::Mac;
use wartui_proto::node::{
    ASSIGNED_BEAT_MS, CHANNEL_DWELL_MS, DwellTally, IDLE_BEAT_MS, ListenTally,
};
use wartui_proto::ota::image::{DIGEST_LEN, appended_digest_of};
use wartui_proto::ota::{Receiver, SectorSink};
use wartui_proto::plan::{ChannelPool, ChannelSet, NUM_SCAN_CHANNELS, PlanSettings, SCAN_CHANNELS};
use wartui_proto::radio_link::RadioHealth;
use wartui_proto::radio_link::update::{Op, Received, receive};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::log::{
    CloseReason, FORMAT_VERSION, Kind, Opened, RECORD_MAX, encode_closed, encode_message,
    encode_opened,
};
use wartui_proto::sd::{BLOCK, SdSpeed, format};

use crate::{BridgeCore, BridgeInfo, LinkEvent, LinkHandle, TransportError, link_pair};

mod wire;
pub use wire::{WireDown, WireSim, WireUp};

/// The weakest frame a healthy simulated node hears, in dBm.
pub const HEARD_FLOOR: i8 = -95;

/// The weakest frame a node hears on a channel it is deaf on, in dBm ([`SimConfig::deaf`]).
pub const DEAF_FLOOR: i8 = -80;

/// The dwells a near-total deaf node takes to hear one frame on its deaf channel
/// ([`SimDeaf::near_total`]).
pub const NEAR_TOTAL_DWELLS: u32 = 100;

/// How long a simulated node says a calibration took, in milliseconds.
pub const CALIBRATION_MS: u16 = 45;

/// Frames a dwell hears beyond the channel's networks' beacons: data, probes and the like.
const OTHER_FRAMES_PER_DWELL: u32 = 8;

/// The address the simulated bridge announces, its C6's: locally administered, as a node's is.
const BRIDGE_MAC: Mac = [0x02, 0x00, 0x00, 0x00, 0xBB, 0x01];

/// How the simulated fleet should behave.
#[derive(Debug, Clone)]
pub struct SimConfig {
    /// How many nodes to pretend are out there, one per slot. Nodes past [`MAX_SLOTS`] are not
    /// started.
    pub node_count: u8,
    /// Time scale. 1.0 is real time; larger runs the fleet faster, which is
    /// what tests want.
    pub speed: f64,
    /// Seeds the fake world, so a run is reproducible.
    pub seed: u64,
    /// Size of the imaginary neighborhood.
    pub wifi_networks: u16,
    /// Chance per advertiser slot in a scan that a BLE advertiser shows up, for the
    /// one node holding the Bluetooth assignment. BLE addresses rotate for privacy,
    /// so these never dedup and keep the stream alive.
    ///
    /// Per scan rather than per dwell, because such a node dwells on nothing: it
    /// runs one scan after another, and each has [`ADVERTISERS_PER_SCAN`] slots
    /// in it.
    ///
    /// A rate rather than a model; what is faithful is *who* emits these, so a
    /// fleet where nobody was asked reports no Bluetooth at all.
    pub ble_chance: f64,
    /// Give a network a new address once it has been heard this many times, as a moving
    /// fleet leaves networks behind and meets new ones.
    ///
    /// `None`, the default, keeps the neighborhood the same forever, which is a parked
    /// fleet. Counted per network across the whole fleet, and on every hearing rather than
    /// every report, so a node whose ring suppresses a network still moves it on.
    pub sightings_per_address: Option<u32>,
    /// The index of one node that heartbeats a minor version behind [`NODE_VERSION`].
    ///
    /// `None` by default. A test knob: no CLI flag sets it. The host shows such a node as
    /// `needs update`, and the bridge never assigns it.
    pub outdated_node: Option<u8>,
    /// The index of one node that heartbeats with its radio off
    /// ([`Capabilities::radio_off`]) and scans nothing, from every boot.
    ///
    /// `None` by default. A test knob: no CLI flag sets it. The host shows such a node as
    /// `radio off`, and the bridge never assigns it.
    pub radio_off_node: Option<u8>,
    /// The firmware version every node but [`Self::outdated_node`] heartbeats.
    /// [`NODE_VERSION`] by default; `wartui update-nodes --sim` sets an older one, so the fleet has
    /// something to update to.
    pub fleet_version: Version,
    /// The index of one node that never acknowledges this share of the update chunks sent to it,
    /// so the bridge answers them `Undelivered`, as a node bus transfer that fails every try is.
    /// `None` by default. A test knob, for the host's go-back.
    pub lossy_node: Option<(u8, f64)>,
    /// The index of one node whose updated image is never confirmed: it ignores the host
    /// while on trial and rolls back to its old image after three boots. `None` by default.
    /// A test knob, for the host's rollback detection.
    pub rejecting_node: Option<u8>,
    /// The index of one node whose `Verified` status is lost on the way to the host: it
    /// switches and reboots all the same. `None` by default. A test knob, for the host's
    /// recovery from a lost `Verified`.
    pub mute_verified_node: Option<u8>,
    /// Counts the chunk commands answered `NoImage`: each sent before the cache verified the
    /// image it names. `None` by default. A test knob, for the host's wait on the upload.
    pub no_image_answers: Option<Arc<AtomicU32>>,
    /// The bridge's cache drops its image once it has built this many chunks from it, as a P4
    /// that reboots or whose host gate closes does. `None` by default. A test knob, for the
    /// host's answer to a lost cache.
    pub drop_cache_after: Option<u32>,
    /// The channel pool the bridge holds when the simulator starts, which `Status` reports until
    /// a `SetPool` changes it. [`ChannelPool::All`] by default, as a P4 with none stored.
    pub pool: ChannelPool,
    /// The planner the bridge deals with when the simulator starts, which `Status` reports until
    /// a `SetPlanner` changes it. [`PlanSettings::DEFAULT`] by default, as a P4 with none stored.
    pub planner: PlanSettings,
    /// How long the bridge takes over each command before handling it, on the bridge's clock, as
    /// a slow link writes one command at a time. Zero by default. A test knob, for a sender's
    /// pacing over Bluetooth.
    pub command_latency: Duration,
    /// The version the bridge announces. [`BRIDGE_VERSION`] by default. A test knob, for what a
    /// host leaves out with an older bridge.
    pub bridge_version: Version,
    /// Counts the `RestartNodes` the bridge takes. `None` by default. A test knob, for when a
    /// host asks.
    pub restart_requests: Option<Arc<AtomicU32>>,
    /// The bridge takes an update of its own image, and how it boots after one. `None` by
    /// default: it refuses every `Begin`, as a P4 with no second app slot does, and its `Ready`
    /// names no image. A test knob, for a host's device update.
    pub bridge_update: Option<SimBridgeUpdate>,
    /// One node deaf on one channel, from the start or later, until it calibrates for the host.
    /// `None` by default. A test knob, for the host's deaf-node recovery: no CLI flag sets it.
    pub deaf: Option<SimDeaf>,
}

/// One node deaf on one channel ([`SimConfig::deaf`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimDeaf {
    /// The node's index.
    pub node: u8,
    /// The channel it is deaf on.
    pub channel: u8,
    /// How many dwells on the channel it hears normally before it goes deaf there: `0` is deaf from
    /// the start. A power-cycle does not start the count again.
    pub after_dwells: u32,
    /// How many host-asked calibrations it stays deaf through: `0` is cured by the first, and
    /// `u32::MAX` never is.
    pub stays_through: u32,
    /// It hears one frame in [`NEAR_TOTAL_DWELLS`] dwells on the channel, and no network there,
    /// rather than every network stronger than [`DEAF_FLOOR`].
    pub near_total: bool,
}

/// How the simulated bridge takes an update of its own image ([`SimConfig::bridge_update`]).
#[derive(Debug, Clone)]
pub struct SimBridgeUpdate {
    /// The digest its `Ready` names before the update.
    pub running: [u8; DIGEST_LEN],
    /// The image it boots after `Install`.
    pub boots: SimBoot,
    /// Counts the `Abort`s it takes. `None` counts nothing.
    pub aborts: Option<Arc<AtomicU32>>,
}

/// The image the simulated bridge boots after `Install`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimBoot {
    /// The image sent, on trial until the next host frame, at [`BRIDGE_VERSION`].
    Sent,
    /// The image it ran before, at [`SimConfig::bridge_version`]: a rollback.
    RolledBack,
    /// Another image, named by this digest, at [`BRIDGE_VERSION`].
    Other([u8; DIGEST_LEN]),
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            node_count: 3,
            speed: 1.0,
            seed: 0x5EED,
            wifi_networks: 120,
            ble_chance: 0.15,
            sightings_per_address: None,
            outdated_node: None,
            radio_off_node: None,
            fleet_version: NODE_VERSION,
            lossy_node: None,
            rejecting_node: None,
            mute_verified_node: None,
            no_image_answers: None,
            drop_cache_after: None,
            pool: ChannelPool::All,
            planner: PlanSettings::DEFAULT,
            command_latency: Duration::ZERO,
            bridge_version: BRIDGE_VERSION,
            restart_requests: None,
            bridge_update: None,
            deaf: None,
        }
    }
}

/// `version` one minor back, patch kept: what [`SimConfig::outdated_node`] announces, and
/// what tests use for a node that needs an update.
///
/// # Panics
/// When `version`'s minor is 0, which has no minor before it.
#[must_use]
pub fn minor_behind(version: Version) -> Version {
    let Some(minor) = version.minor.checked_sub(1) else {
        panic!("{version} has no minor before it; give the outdated node another version");
    };
    Version { minor, ..version }
}

/// Advertisers one simulated scan can turn up, each subject to
/// [`SimConfig::ble_chance`].
///
/// A scan and not a dwell: the node holding the Bluetooth assignment sniffs no Wi-Fi,
/// so it runs one scan after another, and one advertiser a scan would be a trickle
/// where an ordinary room is a stream — a real scan hears about fifty
/// (`docs/phase-1-findings.md`), most of them addresses it has never seen.
const ADVERTISERS_PER_SCAN: usize = 12;

/// How long one simulated Bluetooth scan holds the antenna, mirroring
/// `firmware/node/src/ble.rs`'s `SCAN_MS`. Simulated time rather than wall time, so
/// the fake scan costs nothing but a tick of the paused clock.
const SCAN_MS: u32 = 500;

/// How long a simulated node stays in update mode without an update record, mirroring the
/// firmware's `SILENCE`.
const UPDATE_SILENCE_MS: u64 = 30_000;

/// Boots a trial image gets before the node rolls back, the firmware's own
/// [`wartui_proto::ota::TRIAL_BOOTS`]. A [`SimConfig::rejecting_node`] spends one idle beat on
/// each.
const TRIAL_BOOTS: u64 = wartui_proto::ota::TRIAL_BOOTS as u64;

/// The bytes an update slot holds, as `firmware/node/partitions.csv` sizes it.
const SLOT_CAPACITY: u32 = 0x1E_0000;

/// The bytes the bridge's app slot holds, as `firmware/p4-bridge/partitions.csv` sizes `ota_0`
/// and `ota_1`.
const BRIDGE_SLOT_CAPACITY: u32 = 0x7F_0000;

/// How long the carrier holds a power-cycled node off, the P4's `POWER_OFF`
/// (`firmware/p4-bridge/src/carrier.rs`). On the bridge's clock, so [`SimConfig::speed`] does not
/// scale it.
const POWER_OFF: Duration = Duration::from_secs(1);

/// The bytes the bridge's node image cache holds, the P4's `CACHE_MAX`.
const CACHE_CAPACITY: usize = 2 * 1024 * 1024;

/// The simulated microSD card's blocks: a "32 GB" card, 30,436 MiB.
const SD_BLOCKS: u64 = 62_333_952;

/// How long the simulated card takes to format. On the bridge's clock.
const SD_FORMAT: Duration = Duration::from_secs(2);

/// The lines in each simulated log file after its `Opened`: enough for two `SdData` frames.
const SD_LOG_LINES: u32 = 40;

/// A simulated node's heap, in bytes: the node firmware's two regions, 64 and 36 KiB.
const SIM_HEAP: u32 = 100 * 1024;
/// How far above its use a simulated node's heap high water sits.
const SIM_HEAP_PEAK: u32 = 2 * 1024;

/// The simulated bridge's own health: a warm P4, a C6 a little cooler, a steady rail and a
/// fixed heap.
const SIM_HEALTH: BridgeHealth = BridgeHealth {
    p4_die_temp: DieTemp::from_c(45),
    radio: Some(RadioHealth {
        die_temp: DieTemp::from_c(42),
        vdd: Vdd::from_mv(3_300),
        heap_used: 96 * 1024,
        heap_free: 64 * 1024,
        heap_high_water: 104 * 1024,
    }),
};

/// The simulated microSD card: what `Status` reports, when a running format ends, whether it
/// logs, and the log's files.
struct SimSd {
    card: SdStatus,
    done_at: Option<tokio::time::Instant>,
    log_on: bool,
    speed: SdSpeed,
    /// The log's files, `LOG/NNNNNNNN.BIN`, by number.
    files: BTreeMap<u32, Vec<u8>>,
    /// The file the log writes, when one is open.
    open: Option<u32>,
    /// Files opened so far, which numbers each file's part.
    opened: u16,
    /// The uptime of the open file's last record, which a `Closed` record never precedes.
    stamped: u32,
}

impl SimSd {
    fn new() -> Self {
        let card_mb = u32::try_from(SD_BLOCKS / 2048).unwrap_or(u32::MAX);
        Self {
            card: SdStatus::card(SdState::NoFat32, card_mb, None),
            done_at: None,
            log_on: true,
            speed: SdSpeed::default(),
            files: BTreeMap::new(),
            open: None,
            opened: 0,
            stamped: 0,
        }
    }

    /// The card as `Status` reports it, its log and speed included.
    fn status(&self) -> SdStatus {
        let log = match (self.log_on, self.open) {
            (false, _) => SdLog::OFF,
            (true, Some(file)) => {
                SdLog { on: true, state: SdLogState::Writing, file: Some(file), ..SdLog::OFF }
            }
            (true, None) => SdLog { on: true, state: SdLogState::Waiting, ..SdLog::OFF },
        };
        SdStatus { log, speed: self.speed, ..self.card }
    }

    /// Start a format, or `Busy` while one runs.
    fn format(&mut self) -> Option<BridgeToHost> {
        if self.done_at.is_some() {
            return Some(BridgeToHost::SdFormatted { outcome: SdFormatOutcome::Busy });
        }
        self.card = SdStatus { state: SdState::Formatting, free_mb: None, ..self.card };
        self.files.clear();
        self.open = None;
        self.done_at = Some(tokio::time::Instant::now() + SD_FORMAT);
        None
    }

    /// End the running format, with `volume_id` for the volume it writes, at bridge uptime
    /// `now_ms`.
    fn finish(&mut self, volume_id: u32, now_ms: u32) -> BridgeToHost {
        self.done_at = None;
        let outcome = match format::plan(SD_BLOCKS, volume_id) {
            Ok(layout) => {
                let free_mb = Some(layout.free_mb());
                self.card = SdStatus { state: SdState::Ready, free_mb, ..self.card };
                SdFormatOutcome::Done
            }
            Err(_) => {
                self.card = SdStatus { state: SdState::Failed, free_mb: None, ..self.card };
                SdFormatOutcome::Failed
            }
        };
        self.log(now_ms);
        BridgeToHost::SdFormatted { outcome }
    }

    /// Set the log on or off at bridge uptime `now_ms`: off closes the open file, on opens one.
    fn set_log(&mut self, on: bool, now_ms: u32) {
        self.log_on = on;
        if !on && let Some(file) = self.open.take() {
            self.close(file, CloseReason::SettingOff, now_ms);
        }
        self.log(now_ms);
    }

    /// Open the next file, one past the highest on the card, when the log is on, the card ready
    /// and no file open, as the writer does. It holds a short log: its `Opened`, then a few lines.
    fn log(&mut self, now_ms: u32) {
        if !self.log_on || self.card.state != SdState::Ready || self.open.is_some() {
            return;
        }
        // The simulated lines run ahead of the clock; a new file starts after the last.
        let now_ms = now_ms.max(self.stamped);
        let number = self.files.last_key_value().map_or(1, |(&highest, _)| highest + 1);
        let opened = Opened {
            version: FORMAT_VERSION,
            file: number,
            part: self.opened,
            opened_ms: u64::from(now_ms),
            fw_version: ShortStr::try_from(BRIDGE_VERSION.to_string().as_str()).unwrap_or_default(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            slot: ShortStr::try_from("ota_0").unwrap_or_default(),
            trial: false,
            image: None,
            card_mb: self.card.card_mb,
            free_mb: self.card.free_mb,
            last_panic: None,
        };
        let mut bytes = Vec::new();
        let mut record = [0u8; RECORD_MAX];
        if let Some(n) = encode_opened(&opened, now_ms, &mut record) {
            bytes.extend_from_slice(&record[..n]);
        }
        for line in 1..=SD_LOG_LINES {
            let text = format!("sim: line {line} of a simulated log");
            let message =
                BridgeToHost::Log { message: LogStr::try_from(text.as_str()).unwrap_or_default() };
            let ms = now_ms.saturating_add(line * 250);
            self.stamped = ms;
            if let Some(n) = encode_message(Kind::Frame, &message, ms, &mut record) {
                bytes.extend_from_slice(&record[..n]);
            }
        }
        self.files.insert(number, bytes);
        self.open = Some(number);
        self.opened = self.opened.wrapping_add(1);
    }

    /// End `file` with a `Closed` record for `reason`.
    fn close(&mut self, file: u32, reason: CloseReason, now_ms: u32) {
        let mut record = [0u8; RECORD_MAX];
        let ms = now_ms.max(self.stamped);
        if let (Some(bytes), Some(n)) =
            (self.files.get_mut(&file), encode_closed(reason, ms, &mut record))
        {
            bytes.extend_from_slice(&record[..n]);
        }
    }

    /// Why a file request is refused, as the P4 refuses one: a card with no volume to serve it,
    /// or one formatting.
    fn refused(&self) -> Option<SdFileOutcome> {
        match self.card.state {
            SdState::Ready => None,
            SdState::NoCard => Some(SdFileOutcome::NoCard),
            SdState::NoFat32 => Some(SdFileOutcome::NoVolume),
            SdState::Formatting => Some(SdFileOutcome::Busy),
            SdState::Failed => Some(SdFileOutcome::Failed),
        }
    }

    /// The pages that answer a `ListSdFiles`.
    fn list(&self) -> Vec<BridgeToHost> {
        let page = |files: &[SdFile], end| BridgeToHost::SdFiles {
            files: wartui_proto::heapless::Vec::from_slice(files).unwrap_or_default(),
            end,
        };
        if let Some(outcome) = self.refused() {
            return vec![page(&[], Some(outcome))];
        }
        let files: Vec<SdFile> = self
            .files
            .iter()
            .map(|(&number, bytes)| SdFile { number, size: bytes.len() as u32 })
            .collect();
        // The last page ends the listing, an empty one included.
        let pages = files.len().div_ceil(SD_FILES_MAX).max(1);
        (0..pages)
            .map(|i| {
                let from = (i * SD_FILES_MAX).min(files.len());
                let to = (from + SD_FILES_MAX).min(files.len());
                page(&files[from..to], (i + 1 == pages).then_some(SdFileOutcome::Done))
            })
            .collect()
    }

    /// The frames that answer a `ReadSdFile`: its bytes, or why there are none. A length the
    /// P4's reader refuses, none or past one transfer from the offset's block, is `Failed`.
    fn read(&self, file: u32, offset: u32, len: u16) -> Vec<BridgeToHost> {
        let misuse = len == 0 || u32::from(len) + offset % BLOCK as u32 > u32::from(SD_READ_MAX);
        let bytes = match self.refused() {
            Some(outcome) => Err(outcome),
            None if misuse => Err(SdFileOutcome::Failed),
            None => self.files.get(&file).ok_or(SdFileOutcome::NoFile),
        };
        let bytes = bytes.and_then(|bytes| {
            let start = offset as usize;
            if start >= bytes.len() { Err(SdFileOutcome::PastEnd) } else { Ok(bytes) }
        });
        match bytes {
            Err(outcome) => vec![BridgeToHost::SdRead { file, offset, outcome }],
            Ok(bytes) => {
                let end = (offset as usize + usize::from(len)).min(bytes.len());
                (offset as usize..end)
                    .step_by(SD_DATA_MAX)
                    .map(|at| BridgeToHost::SdData {
                        file,
                        offset: at as u32,
                        bytes: SdDataBytes::from_slice(&bytes[at..(at + SD_DATA_MAX).min(end)])
                            .unwrap_or_default(),
                    })
                    .collect()
            }
        }
    }

    /// Delete `file` at bridge uptime `now_ms`. The open file is closed first, and the log goes on
    /// in the next.
    fn delete(&mut self, file: u32, now_ms: u32) -> BridgeToHost {
        let outcome = match self.refused() {
            Some(outcome) => outcome,
            None if !self.files.contains_key(&file) => SdFileOutcome::NoFile,
            None => {
                if self.open == Some(file) {
                    self.open = None;
                    self.close(file, CloseReason::Deleted, now_ms);
                }
                self.files.remove(&file);
                self.log(now_ms);
                SdFileOutcome::Done
            }
        };
        BridgeToHost::SdDeleted { file, outcome }
    }
}

/// Wait until `at`, or forever with none.
async fn until(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// What the bus delivers to a simulated node.
///
/// Mirrors what the firmware reads from the P4's records: an assignment to adopt, a stop, an
/// update record, as received, or the confirmation of an image on trial.
#[derive(Debug, Clone)]
enum SimCommand {
    Assign(Assign),
    Stop,
    Update(u8, Vec<u8>),
    Confirm,
    /// It was asked to calibrate its receiver again, by the host or by the bridge after a boot.
    Recalibrate {
        host: bool,
    },
    /// The carrier switched the node off and on.
    PowerCycle,
}

/// What the bridge needs to know to route a record to one node.
#[derive(Debug)]
struct Route {
    slot: Slot,
    tx: mpsc::Sender<SimCommand>,
    /// The share of update chunks undelivered ([`SimConfig::lossy_node`]).
    chunk_loss: f64,
}

/// A simulated bridge with a simulated fleet behind it.
#[derive(Debug, Clone)]
pub struct SimTransport {
    config: SimConfig,
}

impl SimTransport {
    /// Build a simulator.
    #[must_use]
    pub const fn new(config: SimConfig) -> Self {
        Self { config }
    }

    /// The slot the simulator puts node `index` in.
    ///
    /// # Panics
    /// When `index` is past [`MAX_SLOTS`].
    #[must_use]
    pub fn node_slot(index: u8) -> Slot {
        Slot::from_u8(index).expect("a simulated node sits in a slot")
    }

    /// The MAC the simulator gives node `index`.
    ///
    /// Locally administered (bit 1 of the first octet) so it can never collide
    /// with a real device if a simulated and a real fleet are ever compared.
    #[must_use]
    pub const fn node_mac(index: u8) -> Mac {
        [0x02, 0x00, 0x00, 0x00, 0x00, index]
    }

    /// Start the fleet.
    ///
    /// # Errors
    /// Never fails today; the signature matches the serial transport so the two
    /// are interchangeable at the call site.
    pub fn start(self) -> Result<LinkHandle, TransportError> {
        let (handle, plumbing) = link_pair();
        let world = Arc::new(World::new(&self.config));
        let started = tokio::time::Instant::now();

        // Nothing a node says is observable until the dongle has announced itself,
        // so the fake fleet waits rather than racing it: an unassigned node heartbeats
        // the moment it starts, and a host that has not seen a bridge yet has
        // nowhere to file that.
        let (attached_tx, attached_rx) = tokio::sync::watch::channel(false);
        // What the nodes send, read by the bridge on its way to the host.
        let (up_tx, up_rx) = mpsc::channel(UPLINK_CAPACITY);

        let mut routes: Vec<Route> = Vec::new();
        let mut fleet = Vec::new();
        let present = Arc::new(AtomicU32::new(0));
        let count = self.config.node_count.min(u8::try_from(MAX_SLOTS).unwrap_or(u8::MAX));
        for index in 0..count {
            let (admin_tx, admin_rx) = mpsc::channel(8);
            let chunk_loss = match self.config.lossy_node {
                Some((lossy, rate)) if lossy == index => rate,
                _ => 0.0,
            };
            routes.push(Route { slot: Self::node_slot(index), tx: admin_tx, chunk_loss });
            let version = if self.config.outdated_node == Some(index) {
                minor_behind(NODE_VERSION)
            } else {
                self.config.fleet_version
            };
            let mut node = SimNode::new(index, version);
            node.rejecting = self.config.rejecting_node == Some(index);
            node.radio_off = self.config.radio_off_node == Some(index);
            node.mute_verified = self.config.mute_verified_node == Some(index);
            node.present = Arc::clone(&present);
            node.deaf = self.config.deaf.filter(|deaf| deaf.node == index);
            // Plugged in before the host attached, as a real fleet is: present from the start.
            present.fetch_or(Self::node_slot(index).bit(), Ordering::Relaxed);
            fleet.push((node, admin_rx));
        }

        let planner = Arc::new(SimFleet {
            core: tokio::sync::Mutex::new(Fleet::with_dealer(
                self.config.pool,
                self.config.planner,
            )),
            routes,
            present,
            started,
            wake: tokio::sync::Notify::new(),
            calibrator: Mutex::new(Calibrator::new()),
            calibrate_wake: tokio::sync::Notify::new(),
            speed: self.config.speed,
            events: plumbing.events.clone(),
        });
        let no_image = self.config.no_image_answers.clone();
        let drop_cache_after = self.config.drop_cache_after;
        let command_latency = self.config.command_latency;
        let version = self.config.bridge_version;
        let restart_requests = self.config.restart_requests.clone();
        let update = self.config.bridge_update.clone();
        tokio::spawn(run_uplink(up_rx, Arc::clone(&planner)));
        tokio::spawn(run_clock(Arc::clone(&planner)));
        tokio::spawn(run_calibrations(Arc::clone(&planner)));
        tokio::spawn(run_bridge(
            plumbing,
            Bridge {
                fleet: planner,
                attached: attached_tx,
                no_image,
                drop_cache_after,
                command_latency,
                version,
                restart_requests,
                update,
            },
        ));
        for (node, admin_rx) in fleet {
            tokio::spawn(run_node(
                node,
                Arc::clone(&world),
                up_tx.clone(),
                admin_rx,
                self.config.speed,
                attached_rx.clone(),
            ));
        }
        Ok(handle)
    }
}

/// The speed the simulated fan reports at `duty`, after the bench sweep in
/// `docs/node-bus-findings.md` § "The lid fan's duty and speed": stopped below 15 %, and about
/// 40 rpm a percent above it, from 450 rpm at 15 % to 3850 at full.
fn sim_fan_rpm(duty: FanDuty) -> u16 {
    match u16::from(duty.get()) {
        pct @ 15.. => 40 * pct - 150,
        _ => 0,
    }
}

/// Records the nodes may have waiting for the bridge.
const UPLINK_CAPACITY: usize = 64;

/// The bridge's fleet planner, shared by the halves that feed it: the host's commands, the
/// nodes' records and the clock.
#[derive(Debug)]
struct SimFleet {
    /// Held while a report it produced is sent, so no record the core reads later can reach the
    /// host ahead of it.
    core: tokio::sync::Mutex<Fleet>,
    routes: Vec<Route>,
    /// Bit n set while the node in the slot whose byte is n has booted, as `Status` reports it.
    present: Arc<AtomicU32>,
    started: tokio::time::Instant,
    /// Raised after every input, since it may move the core's deadline.
    wake: tokio::sync::Notify,
    /// Which node calibrates its receiver next. Never held across an await.
    calibrator: Mutex<Calibrator>,
    /// Raised after an input that moved the calibrator's deadline.
    calibrate_wake: tokio::sync::Notify,
    /// [`SimConfig::speed`], which scales the calibrator's clock.
    speed: f64,
    events: mpsc::Sender<LinkEvent>,
}

impl SimFleet {
    /// The bridge's clock, the time the core runs on.
    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The time the calibrator runs on: the bridge's clock, scaled as node time is.
    fn node_ms(&self) -> u64 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ms = (self.started.elapsed().as_secs_f64() * 1000.0 * self.speed) as u64;
        ms
    }

    /// Give the calibrator an input, waking [`run_calibrations`] when it moved the deadline.
    fn calibration(&self, input: impl FnOnce(&mut Calibrator, u64)) {
        let mut core = self.calibrator.lock().unwrap_or_else(PoisonError::into_inner);
        let before = core.next_deadline_ms();
        input(&mut core, self.node_ms());
        if core.next_deadline_ms() != before {
            self.calibrate_wake.notify_one();
        }
    }

    /// Hand every record the core owes to its node, telling the core how each went. Returns the
    /// report, if the plan changed.
    fn pump(&self, core: &mut Fleet) -> Option<Report> {
        let now = self.now_ms();
        while let Some(to) = core.next_send(now) {
            match self.offer(to) {
                Ok(()) => core.on_delivered(to.id, now),
                Err(_) => core.on_undelivered(to.id, now),
            }
        }
        core.take_report()
    }

    /// [`Self::pump`] after an input, waking the clock, since the input may have moved the core's
    /// deadline.
    fn after_input(&self, core: &mut Fleet) -> Option<Report> {
        self.wake.notify_one();
        self.pump(core)
    }

    /// [`Self::queue`] what the core sends.
    fn offer(&self, to: ToSlot) -> Result<(), Undelivered> {
        let command = match to.msg {
            SlotMsg::Assign(assign) => SimCommand::Assign(assign),
            SlotMsg::Stop => SimCommand::Stop,
        };
        self.queue(to.slot, command)
    }

    /// Put `command` in the inbox of the node in `slot` without waiting, as the P4 queues a record
    /// in a downlink.
    fn queue(&self, slot: Slot, command: SimCommand) -> Result<(), Undelivered> {
        let route = self
            .routes
            .iter()
            .find(|route| route.slot == slot)
            .filter(|_| self.present.load(Ordering::Relaxed) & slot.bit() != 0)
            .ok_or(Undelivered::NoNode)?;
        route.tx.try_send(command).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => Undelivered::QueueFull,
            mpsc::error::TrySendError::Closed(_) => Undelivered::NoNode,
        })
    }

    /// Switch the nodes in `slots`, one bit a slot byte, off and on. Fails once the host is gone.
    async fn power_cycle(&self, slots: u32) -> Result<(), ()> {
        let cycled: Vec<&Route> =
            self.routes.iter().filter(|route| route.slot.bit() & slots != 0).collect();
        if cycled.is_empty() {
            return Ok(());
        }
        let off = cycled.iter().fold(0, |bits, route| bits | route.slot.bit());
        self.present.fetch_and(!off, Ordering::Relaxed);
        self.calibration(|core, now| core.on_presence(self.present.load(Ordering::Relaxed), now));
        let mut core = self.core.lock().await;
        core.on_presence(self.present.load(Ordering::Relaxed), self.now_ms());
        let report = self.after_input(&mut core);
        self.say(report).await?;
        drop(core);
        for route in cycled {
            let _ = route.tx.send(SimCommand::PowerCycle).await;
        }
        Ok(())
    }

    /// Send `report` to the host, if there is one. Called with the core still held.
    async fn say(&self, report: Option<Report>) -> Result<(), ()> {
        let Some(report) = report else { return Ok(()) };
        self.events.send(LinkEvent::Message(BridgeToHost::Fleet(report))).await.map_err(|_| ())
    }
}

/// A node record on its way to the bridge, not yet stamped.
struct Uplink {
    slot: Slot,
    kind: UpType,
    body: FromNodeBody,
}

/// Carry every node record to the host, giving each heartbeat to the core and what the calibrator
/// reads to it first.
///
/// The stamp is taken here rather than by the node: one task reads the uplink in order, so the
/// stamps run in the order the host gets them, as the bridge stamps a record where it takes it off
/// the bus. Node tasks run concurrently and can enter the uplink in any order, so none of them
/// stamps its own.
async fn run_uplink(mut up: mpsc::Receiver<Uplink>, fleet: Arc<SimFleet>) {
    while let Some(Uplink { slot, kind, body }) = up.recv().await {
        match kind {
            UpType::Heartbeat => {
                fleet.calibration(|core, now| core.on_heartbeat(slot, &body, now));
            }
            UpType::Recalibrated => {
                fleet.calibration(|core, now| core.on_recalibrated(slot, &body, now));
            }
            _ => {}
        }
        let mut core = fleet.core.lock().await;
        if kind == UpType::Heartbeat {
            core.on_heartbeat(slot, &body, fleet.now_ms());
            let report = fleet.after_input(&mut core);
            if fleet.say(report).await.is_err() {
                return;
            }
        }
        let msg = BridgeToHost::FromNode {
            slot,
            rx_us: elapsed_us(fleet.started),
            kind: kind.as_u8(),
            body,
        };
        if fleet.events.send(LinkEvent::Message(msg)).await.is_err() {
            return;
        }
    }
}

/// Give the core the time at its next deadline, or when an input may have moved it.
async fn run_clock(fleet: Arc<SimFleet>) {
    loop {
        let deadline = fleet.core.lock().await.next_deadline_ms();
        match deadline {
            Some(ms) => {
                let at = fleet.started + Duration::from_millis(ms);
                tokio::select! {
                    () = tokio::time::sleep_until(at) => {}
                    () = fleet.wake.notified() => {}
                }
            }
            None => fleet.wake.notified().await,
        }
        let mut core = fleet.core.lock().await;
        core.on_tick(fleet.now_ms());
        let report = fleet.pump(&mut core);
        if fleet.say(report).await.is_err() || fleet.events.is_closed() {
            return;
        }
    }
}

/// Ask each node that booted to calibrate its receiver, one at a time, as the calibrator says.
async fn run_calibrations(fleet: Arc<SimFleet>) {
    let locked = || fleet.calibrator.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let deadline = locked().next_deadline_ms();
        match deadline {
            Some(ms) => {
                // A millisecond past it, so rounding never wakes this short of it. Woken short, it
                // would find the deadline passed and nothing due, and spin.
                let at = fleet.started + scaled(ms, fleet.speed) + Duration::from_millis(1);
                tokio::select! {
                    () = tokio::time::sleep_until(at) => {}
                    () = fleet.calibrate_wake.notified() => {}
                }
            }
            None => fleet.calibrate_wake.notified().await,
        }
        if fleet.events.is_closed() {
            return;
        }
        let mut core = locked();
        let now = fleet.node_ms();
        core.on_tick(now);
        if let Some(Ask { slot, id }) = core.next_send(now) {
            match fleet.queue(slot, SimCommand::Recalibrate { host: false }) {
                Ok(()) => core.on_delivered(id, now),
                Err(_) => core.on_undelivered(id, now),
            }
        }
        while let Some(note) = core.take_note() {
            tracing::debug!(?note, "simulated calibration");
        }
    }
}

/// What the dongle half starts with.
struct Bridge {
    fleet: Arc<SimFleet>,
    attached: tokio::sync::watch::Sender<bool>,
    no_image: Option<Arc<AtomicU32>>,
    drop_cache_after: Option<u32>,
    command_latency: Duration,
    version: Version,
    restart_requests: Option<Arc<AtomicU32>>,
    update: Option<SimBridgeUpdate>,
}

/// One life of the simulated bridge, from its announcement to its next reboot.
struct Life {
    /// What it announces. Its uptime is the announcement's, 0.
    info: BridgeInfo,
    /// Whether this host reads its `Ready`'s rest: another major it does not.
    compatible: bool,
    began: tokio::time::Instant,
}

impl Life {
    /// A life that begins now, announcing `info`.
    fn new(info: BridgeInfo) -> Self {
        let compatible = info.core().compatible();
        Self { info, compatible, began: tokio::time::Instant::now() }
    }

    /// Its `Ready`'s frozen core now, as this host reads it.
    fn core(&self) -> BridgeCore {
        let core = BridgeCore { uptime_ms: elapsed_ms(self.began), ..self.info.core() };
        if self.compatible {
            core
        } else {
            BridgeCore { standing: Standing::of(self.info.version, BRIDGE_VERSION, false), ..core }
        }
    }

    /// The life it boots after `Install`, as `update` says, with the image sent in `slot`. A
    /// rollback returns to `version`, the one it announced at the start.
    fn after_install(&self, update: &SimBridgeUpdate, version: Version, slot: &SimSlot) -> Self {
        let (image, version, trial) = match update.boots {
            SimBoot::Sent => (appended_digest_of(&slot.flash), BRIDGE_VERSION, Trial::OnTrial),
            SimBoot::RolledBack => (Some(update.running), version, Trial::Settled),
            SimBoot::Other(digest) => (Some(digest), BRIDGE_VERSION, Trial::Settled),
        };
        Self::new(BridgeInfo { image, version, trial, uptime_ms: 0, ..self.info.clone() })
    }
}

/// Say `life`'s announcement, as the P4's reaches a host that attaches: its `Ready`, the
/// receiver's fault and the plan. An incompatible life says its `Ready` alone, and its nodes'
/// records stay off the link. Fails once the host is gone.
async fn announce(
    plumbing: &crate::LinkPlumbing,
    fleet: &SimFleet,
    attached: &tokio::sync::watch::Sender<bool>,
    life: &Life,
) -> Result<(), ()> {
    let core = life.core();
    plumbing.compatibility.heard(&core);
    if !life.compatible {
        let unread = LinkEvent::Incompatible { core, fresh: true };
        return plumbing.events.send(unread).await.map_err(|_| ());
    }
    plumbing.events.send(LinkEvent::Connected(life.info.clone())).await.map_err(|_| ())?;
    // A P4 with nothing on its GPS port says so with each announcement.
    let no_gps =
        BridgeToHost::Error { message: LogStr::try_from(NO_GPS_RECEIVER).unwrap_or_default() };
    plumbing.events.send(LinkEvent::Message(no_gps)).await.map_err(|_| ())?;
    // A host attaching hears the plan, as the P4's announcement carries it.
    let report = fleet.core.lock().await.report();
    fleet.say(Some(report)).await?;
    let _ = attached.send(true);
    Ok(())
}

/// The dongle half: announces itself, routes records to nodes, plans the fleet, answers status.
/// Each command counts done once handled.
async fn run_bridge(mut plumbing: crate::LinkPlumbing, bridge: Bridge) {
    let Bridge {
        fleet,
        attached,
        no_image,
        mut drop_cache_after,
        command_latency,
        version,
        restart_requests,
        update,
    } = bridge;
    let (routes, present, started) = (&fleet.routes, &*fleet.present, fleet.started);
    let info = BridgeInfo {
        mac: BRIDGE_MAC,
        fw_version: format!("{}-sim", env!("CARGO_PKG_VERSION")),
        // A simulated bridge has only ever just been switched on, so anything else
        // here is a fault on screen that no amount of looking could explain.
        reset_cause: ResetCause::PowerOn,
        last_phase: LoopPhase::Unknown,
        // Announced the instant it came up.
        uptime_ms: 0,
        // Every slot driven, so a full simulated fleet shows silk names.
        node_board: NodeBoard::Carrier14,
        // The C6 behind the P4, as the real bridge reports it.
        radio: Some(RadioInfo {
            mac: BRIDGE_MAC,
            fw_version: wartui_proto::link::ShortStr::try_from(concat!(
                env!("CARGO_PKG_VERSION"),
                "-sim"
            ))
            .unwrap_or_default(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 0,
        }),
        // No image to name unless it takes updates: it holds no slot.
        image: update.as_ref().map(|update| update.running),
        version,
        trial: Trial::Settled,
    };
    let mut life = Life::new(info);
    if announce(&plumbing, &fleet, &attached, &life).await.is_err() {
        return;
    }

    let mut rng = Xorshift::new(0x0DD5_EED5);
    let mut cache = sim_cache();
    // The receiver for its own image, and the slot it writes, when it takes updates.
    let mut own = Box::new(Receiver::new(Board::Esp32p4));
    let mut slot = update.as_ref().map(|_| SimSlot::new(BRIDGE_SLOT_CAPACITY));
    let mut fan_duty = FanDuty::FULL;
    let mut wardrive_esp = false;
    let mut sd = SimSd::new();
    // When the pairing window an `OpenPairing` opened closes.
    let mut pairing_until: Option<tokio::time::Instant> = None;

    loop {
        // A format ending first, so a `Status` asked for after it shows the card ready.
        let cmd = tokio::select! {
            biased;
            () = until(sd.done_at) => {
                let now_ms = elapsed_ms(started);
                let answer = sd.finish(now_ms, now_ms);
                if plumbing.events.send(LinkEvent::Message(answer)).await.is_err() {
                    return;
                }
                continue;
            }
            cmd = plumbing.commands.recv() => match cmd {
                Some(cmd) => cmd,
                None => return,
            },
        };
        if !command_latency.is_zero() {
            tokio::time::sleep(command_latency).await;
        }
        // The first host frame a trial image decodes confirms it, as on the P4.
        if life.info.trial == Trial::OnTrial {
            life.info.trial = Trial::Settled;
        }
        // Set by an `Install` of a verified image: the bridge reboots once the command is done.
        let mut reboot = false;
        'handled: {
            // The planner's commands are answered by the report they produce, sent with the core held.
            let planned = match &cmd {
                HostToBridge::StartScan { bluetooth } => Some(Plan::Start(*bluetooth)),
                HostToBridge::StopScan => Some(Plan::Stop),
                HostToBridge::SetPool { pool } => Some(Plan::Pool(*pool)),
                HostToBridge::SetPlanner { planner } => Some(Plan::Planner(*planner)),
                _ => None,
            };
            if let Some(plan) = planned {
                let mut core = fleet.core.lock().await;
                let now = fleet.now_ms();
                match plan {
                    Plan::Start(bluetooth) => core.start(bluetooth, now),
                    Plan::Stop => core.stop(now),
                    Plan::Pool(pool) => core.set_pool(pool, now),
                    Plan::Planner(planner) => core.set_dealer(planner, now),
                }
                let report = fleet.after_input(&mut core);
                if fleet.say(report).await.is_err() {
                    return;
                }
                break 'handled;
            }
            if let HostToBridge::GetStatus = cmd {
                // The status, then the plan, with the core held so nothing it reads comes between.
                let core = fleet.core.lock().await;
                let status = BridgeToHost::Status {
                    rx_count: 0,
                    dropped_tx: 0,
                    uptime_ms: elapsed_ms(started),
                    rx_oversize: 0,
                    queues: wartui_proto::link::QueueStats::new(),
                    radio_link: RadioLinkStats::default(),
                    host_uart_errors: 0,
                    fan: Some(FanStats { duty: fan_duty, rpm: Some(sim_fan_rpm(fan_duty)) }),
                    supply: Some(SupplyStats {
                        lost: 0,
                        lost_at_ms: None,
                        back_at_ms: None,
                        out: false,
                    }),
                    pool: core.pool(),
                    planner: *core.dealer(),
                    scan: core.mode(),
                    ble: core.bluetooth(),
                    present: present.load(Ordering::Relaxed),
                    sd: Some(sd.status()),
                    // A host on USB, and no Bluetooth link to report.
                    bluetooth: BluetoothStatus {
                        owner: HostOwner::Usb,
                        window: pair_window(pairing_until),
                        wardrive_esp,
                        ..BluetoothStatus::default()
                    },
                    health: SIM_HEALTH,
                };
                if plumbing.events.send(LinkEvent::Message(status)).await.is_err()
                    || fleet.say(Some(core.report())).await.is_err()
                {
                    return;
                }
                break 'handled;
            }
            // A listing or a read answers in several frames.
            let frames = match cmd {
                HostToBridge::ListSdFiles => Some(sd.list()),
                HostToBridge::ReadSdFile { file, offset, len } => Some(sd.read(file, offset, len)),
                _ => None,
            };
            if let Some(frames) = frames {
                for frame in frames {
                    if plumbing.events.send(LinkEvent::Message(frame)).await.is_err() {
                        return;
                    }
                }
                break 'handled;
            }
            if let HostToBridge::Identify = cmd {
                // The same life answering again, as the real bridge's `Ready` reads through the
                // gate.
                let core = life.core();
                let again = if life.compatible {
                    LinkEvent::Again(core)
                } else {
                    LinkEvent::Incompatible { core, fresh: false }
                };
                if plumbing.events.send(again).await.is_err() {
                    return;
                }
                break 'handled;
            }
            let reply = match cmd {
                // Answered above.
                HostToBridge::Identify => None,
                // No receiver on its GPS port to write to.
                HostToBridge::GpsWrite { .. } => None,
                // Answered above.
                HostToBridge::GetStatus
                | HostToBridge::StartScan { .. }
                | HostToBridge::StopScan
                | HostToBridge::SetPool { .. }
                | HostToBridge::SetPlanner { .. } => None,
                // Answered by the next `Status`, as on the P4.
                HostToBridge::OpenPairing => {
                    let open = Duration::from_secs(u64::from(PAIR_WINDOW_SECS));
                    pairing_until = Some(tokio::time::Instant::now() + open);
                    None
                }
                // It holds no bond to clear.
                HostToBridge::ClearBonds => None,
                // Answered when the format ends, or at once while one runs.
                HostToBridge::FormatSd => sd.format(),
                HostToBridge::Reset => Some(BridgeToHost::Log {
                    message: LogStr::try_from("simulated reset ignored").unwrap_or_default(),
                }),
                // With no slot to update it refuses as a P4 on a table without one: with a
                // status. An op it cannot read is skipped, as the P4 skips one.
                HostToBridge::Update(bytes) => Op::decode(&bytes).and_then(|op| {
                    if let (Op::Abort { .. }, Some(count)) =
                        (&op, update.as_ref().and_then(|update| update.aborts.as_ref()))
                    {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                    let trial = life.info.trial == Trial::OnTrial;
                    match receive(&mut own, op, slot.as_mut(), trial) {
                        Received::Status(status) => status,
                        Received::Install(_) if slot.is_some() && own.is_verified() => {
                            reboot = true;
                            None
                        }
                        // A rebooted bridge holds no session, and the sender that sent this one
                        // no longer listens.
                        Received::Install(_) if slot.is_some() => None,
                        // Nothing is ever verified, so the P4 answers where its receiver stands.
                        Received::Install(_) => Some(own.status()),
                    }
                    .map(update_status)
                }),
                HostToBridge::ToNode { slot, id, kind, body } => {
                    // Noted on its way, as on the P4, so the calibrator keeps clear of it.
                    let calibrates = kind == DownType::Recalibrate.as_u8();
                    if calibrates {
                        fleet.calibration(|core, now| core.on_host_ask(slot, id, now));
                    }
                    let delivered = deliver(routes, present, slot, kind, &body, &mut rng).await;
                    if calibrates {
                        fleet.calibration(|core, now| match delivered {
                            Ok(()) => core.on_delivered(id, now),
                            Err(_) => core.on_undelivered(id, now),
                        });
                    }
                    Some(match delivered {
                        Ok(()) => BridgeToHost::Delivered { id },
                        Err(reason) => BridgeToHost::Undelivered { id, reason },
                    })
                }
                // An empty socket is switched off and on as well, so it is `Done` too.
                HostToBridge::PowerCycle { slot } => {
                    if fleet.power_cycle(slot.bit()).await.is_err() {
                        return;
                    }
                    Some(BridgeToHost::PowerCycled { slot, outcome: PowerOutcome::Done })
                }
                HostToBridge::RestartNodes => {
                    if let Some(count) = &restart_requests {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                    if fleet.power_cycle(u32::MAX).await.is_err() {
                        return;
                    }
                    Some(BridgeToHost::NodesRestarted { outcome: PowerOutcome::Done })
                }
                // Answered by the next `Status`, as the P4's is.
                HostToBridge::SetFan { duty } => {
                    fan_duty = duty;
                    None
                }
                // No phone ever links: the setting is kept for `Status` alone.
                HostToBridge::SetWardriveEsp { on } => {
                    wardrive_esp = on;
                    None
                }
                // No block is written: the setting changes what `Status` reports.
                HostToBridge::SetSdLog { on } => {
                    sd.set_log(on, elapsed_ms(started));
                    None
                }
                // No card is identified again: the setting changes what `Status` reports.
                HostToBridge::SetSdSpeed { speed } => {
                    sd.speed = speed;
                    None
                }
                // Answered above.
                HostToBridge::ListSdFiles | HostToBridge::ReadSdFile { .. } => None,
                HostToBridge::DeleteSdFile { file } => Some(sd.delete(file, elapsed_ms(started))),
                // An op it cannot read is skipped, as the P4 skips one.
                HostToBridge::CacheImage(bytes) => {
                    Op::decode(&bytes).and_then(|op| cache.take(op)).map(cache_status)
                }
                HostToBridge::ToNodeChunk { slot, id, image, session, offset, len } => {
                    if drop_cache_after == Some(0) {
                        cache.reset();
                    }
                    let mut body = [0u8; UPDATE_CHUNK_MAX];
                    let built = cache
                        .image(image)
                        .and_then(|bytes| cache_chunk_body(bytes, session, offset, len, &mut body));
                    let kind = DownType::UpdateChunk.as_u8();
                    let delivered = match built {
                        Some(n) => {
                            if let Some(left) = &mut drop_cache_after {
                                *left = left.saturating_sub(1);
                            }
                            deliver(routes, present, slot, kind, &body[..n], &mut rng).await
                        }
                        None => {
                            if let Some(count) = &no_image {
                                count.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(Undelivered::NoImage)
                        }
                    };
                    Some(match delivered {
                        Ok(()) => BridgeToHost::Delivered { id },
                        Err(reason) => BridgeToHost::Undelivered { id, reason },
                    })
                }
            };
            if let Some(msg) = reply
                && plumbing.events.send(LinkEvent::Message(msg)).await.is_err()
            {
                return;
            }
        }
        plumbing.commands.done(1);
        if let (true, Some(update), Some(written)) = (reboot, &update, &slot) {
            life = life.after_install(update, version, written);
            *own = Receiver::new(Board::Esp32p4);
            slot = Some(SimSlot::new(BRIDGE_SLOT_CAPACITY));
            // The P4 boots stopped.
            {
                let mut core = fleet.core.lock().await;
                core.stop(fleet.now_ms());
                let _ = fleet.after_input(&mut core);
            }
            // It knows none of its nodes, so it has each calibrate again.
            fleet.calibration(|core, _| *core = Calibrator::new());
            tracing::debug!(image = ?life.info.image, "the simulated device rebooted");
            if announce(&plumbing, &fleet, &attached, &life).await.is_err() {
                return;
            }
        }
    }
}

/// A command for the planner.
enum Plan {
    Start(bool),
    Stop,
    Pool(ChannelPool),
    Planner(PlanSettings),
}

/// `status` as the bridge answers an update of its own image with it.
fn update_status(status: UpdateStatus) -> BridgeToHost {
    let mut buf = [0u8; UPDATE_STATUS_MAX];
    let len = Op::Status(status).encode(&mut buf);
    BridgeToHost::Update(UpdateStatusBytes::from_slice(&buf[..len]).unwrap_or_default())
}

/// `status` as the cache answers it.
fn cache_status(status: UpdateStatus) -> BridgeToHost {
    let mut buf = [0u8; UPDATE_STATUS_MAX];
    let len = Op::Status(status).encode(&mut buf);
    BridgeToHost::CacheImage(UpdateStatusBytes::from_slice(&buf[..len]).unwrap_or_default())
}

/// The bridge's node image cache, as the P4 keeps it in PSRAM: the receiver boxed for its sector
/// buffer.
type SimCache = NodeImageCache<Box<Receiver>, Vec<u8>>;

fn sim_cache() -> SimCache {
    NodeImageCache::new(Box::new(Receiver::new(Board::Esp32c5)), vec![0; CACHE_CAPACITY])
}

/// Hand a record to whichever simulated node sits in `slot`. A slot `present` shows absent, as
/// through a power cycle's hold, has no node to take it, as on the P4.
async fn deliver(
    routes: &[Route],
    present: &AtomicU32,
    slot: Slot,
    kind: u8,
    body: &[u8],
    rng: &mut Xorshift,
) -> Result<(), Undelivered> {
    let route = routes
        .iter()
        .find(|route| route.slot == slot)
        .filter(|_| present.load(Ordering::Relaxed) & slot.bit() != 0)
        .ok_or(Undelivered::NoNode)?;
    let command = match DownMsg::decode(kind, body) {
        Ok(DownMsg::Assign(assign)) => SimCommand::Assign(assign),
        Ok(DownMsg::Stop(_)) => SimCommand::Stop,
        Ok(DownMsg::UpdateConfirm(_)) => SimCommand::Confirm,
        Ok(DownMsg::Recalibrate(_)) => SimCommand::Recalibrate { host: true },
        // Never acknowledged on the bus. A delivered record reaches the node's inbox in order.
        Ok(DownMsg::UpdateChunk(_)) if rng.next_f64() < route.chunk_loss => {
            return Err(Undelivered::Timeout);
        }
        Ok(
            DownMsg::UpdateBegin(_)
            | DownMsg::UpdateChunk(_)
            | DownMsg::UpdateCommit(_)
            | DownMsg::UpdateAbort(_),
        ) => SimCommand::Update(kind, body.to_vec()),
        // The bus carries it; the node reads nothing of it.
        Err(_) => return Ok(()),
    };
    route.tx.send(command).await.map_err(|_| Undelivered::NoNode)
}

/// One simulated node's own state, mirroring the firmware's node-side globals.
#[derive(Debug)]
struct SimNode {
    mac: Mac,
    /// Where it sits on the node bus.
    bus_slot: Slot,
    /// The epoch starts at 0 on a fresh node, so the first assignment of any
    /// epoch always takes. Reported in every heartbeat.
    epoch: u8,
    channels: ChannelSet,
    /// Whether this node was asked to scan Bluetooth.
    holds_ble: bool,
    /// The firmware version its heartbeats announce: [`NODE_VERSION`], unless
    /// [`SimConfig::outdated_node`] picked this node.
    version: Version,
    /// Counts completed sweeps — or scans, for the node holding Bluetooth — the
    /// same way the firmware's does: on the sweep or scan completing, whether or
    /// not a heartbeat goes out then.
    hb_counter: u32,
    /// The supply, die and heap readings each heartbeat carries. Fixed, so no node leaks, and
    /// a little different on each node, so the fleet table's rows differ.
    vdd: Vdd,
    die_temp: DieTemp,
    heap_free: u32,
    /// When this node next sends a heartbeat. `None` while unassigned. Set fresh every time
    /// an assignment is adopted while unassigned, not only the first, so a stale deadline from
    /// before this node was last unassigned never fires early.
    next_beat: Option<tokio::time::Instant>,
    /// This node's next sighting batch counter, mirroring `Node::seq` on the
    /// firmware: it advances only once a batch is delivered.
    seq: u16,
    seen: Box<DedupRing>,
    /// When this node booted, on tokio's clock so a paused test controls it.
    boot: tokio::time::Instant,
    speed: f64,
    rng: Xorshift,
    /// What follows is the update side, mirroring `firmware/common/src/ota.rs`.
    ///
    /// The receiver the firmware links, boxed for its sector buffer.
    receiver: Box<Receiver>,
    slot: SimSlot,
    /// When the last update record arrived; update mode lasts [`UPDATE_SILENCE_MS`] past it
    /// while the receiver holds a session.
    update_heard: tokio::time::Instant,
    /// Running an image not yet confirmed, as each heartbeat says.
    trial: bool,
    /// [`SimConfig::radio_off_node`]: its radio is off, as each heartbeat says.
    radio_off: bool,
    /// [`SimConfig::rejecting_node`]: a trial image here is never confirmed.
    rejecting: bool,
    /// [`SimConfig::mute_verified_node`]: this node's `Verified` never reaches the host.
    mute_verified: bool,
    /// The image to roll back to, and when, while a rejected one is on trial.
    rollback: Option<(Version, tokio::time::Instant)>,
    /// The fleet's slots with a booted node, which the bridge's `Status` reports.
    present: Arc<AtomicU32>,
    /// What it heard on each channel since its last `Listen`.
    listen: ListenTally,
    /// [`SimConfig::deaf`] for this node.
    deaf: Option<SimDeaf>,
    /// Dwells on the channel [`Self::deaf`] names, deaf there yet or not.
    deaf_dwells: u32,
    /// Calibrations the host asked for, which [`Self::deaf`] counts against.
    calibrations: u32,
}

impl SimNode {
    fn new(index: u8, version: Version) -> Self {
        Self {
            mac: SimTransport::node_mac(index),
            bus_slot: SimTransport::node_slot(index),
            version,
            epoch: 0,
            // Nothing until it is told, so a node that has never heard the bridge is not
            // quietly duplicating the fleet's work.
            channels: ChannelSet::empty(),
            holds_ble: false,
            // 1, not 0, matching the firmware's `Node::new`: the counter is never
            // zero, so a fresh node's first heartbeat already carries a value.
            hb_counter: 1,
            vdd: Vdd::from_mv(3300 - 12 * u16::from(index % 4)),
            die_temp: DieTemp::from_c(40 + i16::from(index % 8)),
            heap_free: 40_000 - 256 * u32::from(index % 8),
            next_beat: None,
            seq: 0,
            seen: Box::default(),
            boot: tokio::time::Instant::now(),
            speed: 1.0,
            rng: Xorshift::new(0xA5A5_0000 ^ u64::from(index).wrapping_mul(0x9E37_79B9)),
            receiver: Box::new(Receiver::new(Board::Esp32c5)),
            slot: SimSlot::new(SLOT_CAPACITY),
            update_heard: tokio::time::Instant::now(),
            trial: false,
            radio_off: false,
            rejecting: false,
            mute_verified: false,
            rollback: None,
            present: Arc::default(),
            listen: ListenTally::new(),
            deaf: None,
            deaf_dwells: 0,
            calibrations: 0,
        }
    }

    /// Whether it is deaf on `channel` now.
    fn deaf_on(&self, channel: u8) -> bool {
        self.deaf.is_some_and(|deaf| {
            deaf.channel == channel
                && self.deaf_dwells >= deaf.after_dwells
                && self.calibrations <= deaf.stays_through
        })
    }

    /// Whether it is near-total deaf on `channel`.
    fn near_total_on(&self, channel: u8) -> bool {
        self.deaf_on(channel) && self.deaf.is_some_and(|deaf| deaf.near_total)
    }

    /// Whether this node hears `network` on a dwell: anything on a channel it hears, only what is
    /// stronger than [`DEAF_FLOOR`] on one it is deaf on, and nothing on one it is near-total
    /// deaf on.
    fn hears(&self, network: &Network) -> bool {
        !self.deaf_on(network.channel)
            || (!self.near_total_on(network.channel) && network.rssi >= DEAF_FLOOR)
    }

    /// Add one dwell on `channel`, which heard `beacons` networks, to the next `Listen`.
    fn fold_dwell(&mut self, channel: u8, beacons: u32) {
        let (deaf, near_total) = (self.deaf_on(channel), self.near_total_on(channel));
        if self.deaf.is_some_and(|deaf| deaf.channel == channel) {
            // Saturating: wrapped to 0, it would hear normally again.
            self.deaf_dwells = self.deaf_dwells.saturating_add(1);
        }
        let dwell = if near_total {
            let frames = u32::from(self.deaf_dwells.is_multiple_of(NEAR_TOTAL_DWELLS));
            let heard = (frames > 0).then_some(DEAF_FLOOR);
            DwellTally {
                frames,
                beacons: 0,
                weakest: heard,
                nf_min: heard.map(|_| -97),
                nf_max: heard.map(|_| -92),
            }
        } else {
            let weakest = if deaf { DEAF_FLOOR } else { HEARD_FLOOR };
            DwellTally {
                frames: beacons + OTHER_FRAMES_PER_DWELL,
                beacons,
                weakest: Some(weakest),
                nf_min: Some(-97),
                nf_max: Some(-92),
            }
        };
        self.listen.fold(channel, &dwell);
    }

    /// Mark this node's slot present, as the P4 does on the first good transfer after a boot: an
    /// idle one, which comes before the node's first heartbeat.
    fn booted(&self) {
        self.present.fetch_or(self.bus_slot.bit(), Ordering::Relaxed);
    }

    /// Whether the node is in update mode: heartbeating every second, listening throughout.
    fn updating(&self) -> bool {
        self.receiver.is_active()
    }

    /// Leave update mode once no update record has come for [`UPDATE_SILENCE_MS`].
    fn expire_update(&mut self) {
        if self.updating() && self.update_heard.elapsed() >= scaled(UPDATE_SILENCE_MS, self.speed) {
            self.receiver.reset();
        }
    }

    /// Calibrate its receiver again, for the `host` or the bridge, unless its radio is off or it is
    /// taking an update.
    fn recalibrate(&mut self, host: bool) -> Recalibrated {
        let result = if self.radio_off {
            Recalibration::RadioOff
        } else if self.updating() {
            Recalibration::Updating
        } else {
            self.calibrations = self.calibrations.saturating_add(host.into());
            Recalibration::Calibrated
        };
        let took_ms = if result.attempted() { CALIBRATION_MS } else { 0 };
        Recalibrated { mac: self.mac, result, took_ms }
    }

    /// End a trial on hearing the bridge, unless this node rejects its image.
    fn confirm(&mut self) {
        if self.trial && !self.rejecting {
            self.trial = false;
        }
    }

    /// Act on an update record, returning the status to send back, if any. A `Verified`
    /// image is booted once its status is sent ([`Self::boot_verified`]).
    fn update(&mut self, kind: u8, body: &[u8]) -> Option<UpdateStatus> {
        self.confirm();
        self.update_heard = tokio::time::Instant::now();
        match DownMsg::decode(kind, body).ok()? {
            // An image on trial is the only one known to work, so nothing overwrites it.
            DownMsg::UpdateBegin(msg) if self.trial => Some(UpdateStatus {
                session: msg.session,
                state: UpdateState::FlashError,
                next_offset: 0,
            }),
            DownMsg::UpdateBegin(msg) => Some(self.receiver.begin(&msg, &self.slot)),
            DownMsg::UpdateChunk(msg) => self.receiver.chunk(&msg, &mut self.slot),
            DownMsg::UpdateCommit(msg) => Some(self.receiver.commit(&msg, &mut self.slot)),
            DownMsg::UpdateAbort(msg) => Some(self.receiver.abort(&msg)),
            _ => None,
        }
    }

    /// Reboot into the image the receiver verified, on trial, as the firmware's install does.
    fn boot_verified(&mut self) {
        let Some(version) = self.receiver.version() else { return };
        let old = self.version;
        self.reboot(version);
        self.trial = true;
        if self.rejecting {
            let boots = scaled(TRIAL_BOOTS * u64::from(IDLE_BEAT_MS), self.speed);
            self.rollback = Some((old, tokio::time::Instant::now() + boots));
        }
    }

    /// Roll a rejected image back once its boots are spent.
    fn roll_back_if_due(&mut self) {
        if let Some((old, at)) = self.rollback
            && tokio::time::Instant::now() >= at
        {
            self.reboot(old);
        }
    }

    /// Restart on the image it runs, as the carrier's power switch does. A trial stays a trial,
    /// and a rejected image's rollback stays due, since the trial sector survives the cut.
    fn power_cycle(&mut self) {
        let (trial, rollback) = (self.trial, self.rollback);
        self.reboot(self.version);
        self.trial = trial;
        self.rollback = rollback;
        self.booted();
    }

    /// Start over on `version`, forgetting everything RAM held.
    fn reboot(&mut self, version: Version) {
        self.version = version;
        self.trial = false;
        self.rollback = None;
        self.receiver.reset();
        self.epoch = 0;
        self.channels = ChannelSet::empty();
        self.holds_ble = false;
        self.hb_counter = 1;
        self.next_beat = None;
        self.forget_reported();
        self.listen.clear();
        self.boot = tokio::time::Instant::now();
    }

    /// Whether the node has been told what to scan.
    ///
    /// The channels, or the Bluetooth scan. An empty mask with the flag clear counts
    /// as nothing, the way the firmware counts it: no assignment means "scan nothing", so
    /// reaching this needs a confused planner, and idling is the same answer as never
    /// having been told anything at all.
    fn assigned(&self) -> bool {
        self.epoch != 0 && (!self.channels.is_empty() || self.bluetooth_only())
    }

    /// Whether this node's whole job is Bluetooth.
    fn bluetooth_only(&self) -> bool {
        self.channels.is_empty() && self.scanning_ble()
    }

    /// Apply an assignment, but only when its epoch differs — the same `!=`
    /// comparison the node firmware makes. A node with its radio off takes none.
    ///
    /// Resets `seen` first when the new share changes what this node scans or its
    /// Bluetooth flag, mirroring `Node::adopt`.
    fn apply(&mut self, assign: Assign) {
        if self.radio_off || assign.epoch == self.epoch {
            return;
        }
        if assign.channels != self.channels || assign.scan_ble() != self.scanning_ble() {
            self.forget_reported();
        }
        self.epoch = assign.epoch;
        self.channels = assign.channels;
        self.holds_ble = assign.scan_ble();
    }

    /// Drop the assignment and forget every reported address, mirroring `Node::stop`: the
    /// node idles, heartbeating epoch 0, and adopts the next assignment whatever its epoch.
    fn stop(&mut self) {
        self.forget_reported();
        self.epoch = 0;
        self.channels = ChannelSet::empty();
        self.holds_ble = false;
    }

    /// Whether this node is the one scanning Bluetooth.
    fn scanning_ble(&self) -> bool {
        self.holds_ble
    }

    /// Empty the dedup ring, mirroring `Node::forget_reported`.
    fn forget_reported(&mut self) {
        self.seen.clear();
    }

    /// Whether the firmware would report this sighting now, recording it if so.
    /// A simulated delivery cannot fail, so asking and recording are one step.
    fn worth_reporting(&mut self, network: &Network) -> bool {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let now_ms = (self.boot.elapsed().as_secs_f64() * 1000.0 * self.speed) as u64 as u32;
        let gain_db =
            if self.bluetooth_only() { DEDUP_RSSI_GAIN_BLE_DB } else { DEDUP_RSSI_GAIN_WIFI_DB };
        self.seen.offer(network.bssid, Some(network.rssi), gain_db, now_ms)
    }
}

/// An update slot held in memory, grown as it is written.
#[derive(Debug)]
struct SimSlot {
    flash: Vec<u8>,
    capacity: u32,
}

impl SimSlot {
    const fn new(capacity: u32) -> Self {
        Self { flash: Vec::new(), capacity }
    }

    fn reach(&mut self, end: usize) {
        if self.flash.len() < end {
            self.flash.resize(end, 0xFF);
        }
    }
}

impl SectorSink for SimSlot {
    type Error = ();

    fn capacity(&self) -> u32 {
        self.capacity
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), ()> {
        let (at, len) = (offset as usize, len as usize);
        self.reach(at + len);
        self.flash[at..at + len].fill(0xFF);
        Ok(())
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), ()> {
        let at = offset as usize;
        self.reach(at + data.len());
        self.flash[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }
}

async fn run_node(
    mut node: SimNode,
    world: Arc<World>,
    events: mpsc::Sender<Uplink>,
    mut admin_rx: mpsc::Receiver<SimCommand>,
    speed: f64,
    mut attached: tokio::sync::watch::Receiver<bool>,
) {
    if attached.wait_for(|up| *up).await.is_err() {
        return;
    }
    // Here rather than in `SimNode::new`, which may run outside the runtime and so off
    // the clock a paused test is moving.
    node.boot = tokio::time::Instant::now();
    node.speed = speed;
    let dwell = scaled(u64::from(CHANNEL_DWELL_MS), speed);
    loop {
        node.roll_back_if_due();
        if node.updating() {
            // Update mode: listening throughout, heartbeating every second whatever the
            // assignment, which it keeps to return to.
            if beat(&events, &mut node).await.is_err() {
                return;
            }
            if nap(scaled(u64::from(IDLE_BEAT_MS), speed), &mut admin_rx, &mut node, &events)
                .await
                .is_break()
            {
                return;
            }
            node.expire_update();
            continue;
        }
        if !node.assigned() {
            // Unassigned: reachable throughout and collecting nothing. Heartbeat first and
            // listen after, because a scanning bridge assigns in answer to one — so this is how
            // long joining takes. One idle beat is this node's whole cycle, so the counter
            // advances here too.
            if beat(&events, &mut node).await.is_err() {
                return;
            }
            node.hb_counter = node.hb_counter.wrapping_add(1);
            if nap(scaled(u64::from(IDLE_BEAT_MS), speed), &mut admin_rx, &mut node, &events)
                .await
                .is_break()
            {
                return;
            }
            // An assignment adopted mid-nap: this node has just heartbeated, so its next one
            // is a whole interval out from here rather than immediate — set every time,
            // since a stale deadline from before this node was last unassigned would
            // otherwise fire on the very next dwell.
            if node.assigned() {
                node.next_beat =
                    Some(tokio::time::Instant::now() + scaled(u64::from(ASSIGNED_BEAT_MS), speed));
            }
            continue;
        }

        // Bluetooth is a whole node's job, so this one dwells on nothing: it runs
        // one scan after another, and its counter advances once a scan, regardless
        // of whether a heartbeat goes out on this pass.
        if node.bluetooth_only() {
            if nap(scaled(u64::from(SCAN_MS), speed), &mut admin_rx, &mut node, &events)
                .await
                .is_break()
            {
                return;
            }
            // Stopped during the scan: what it would have heard is not reported.
            if !node.assigned() {
                continue;
            }
            let mut writer = SightingBatchWriter::new(node.seq);
            for _ in 0..ADVERTISERS_PER_SCAN {
                if node.rng.next_f64() >= world.ble_chance {
                    continue;
                }
                let ble = world.ble_sighting(&mut node.rng);
                if !node.worth_reporting(&ble) {
                    continue;
                }
                if !writer.push(&ble.as_msg()) {
                    if flush_batch(&events, &mut node, &writer).await.is_err() {
                        return;
                    }
                    writer = SightingBatchWriter::new(node.seq);
                    // An empty batch always has room for one more record.
                    let _ = writer.push(&ble.as_msg());
                }
            }
            if flush_batch(&events, &mut node, &writer).await.is_err() {
                return;
            }
            node.hb_counter = node.hb_counter.wrapping_add(1);
            if let Some(deadline) = node.next_beat
                && tokio::time::Instant::now() >= deadline
            {
                if beat(&events, &mut node).await.is_err() {
                    return;
                }
                node.next_beat = Some(next_beat_after(deadline, speed));
            }
            continue;
        }

        // A node walks its assigned channels one per step, checking the beat
        // deadline after each, as the firmware does, so the sweep, and therefore the
        // counter, is proportional to how many channels it was given regardless of how
        // the heartbeat timer lines up against it.
        for idx in node.channels.indices() {
            if nap(dwell, &mut admin_rx, &mut node, &events).await.is_break() {
                return;
            }
            // Stopped during the dwell: what it would have heard is not reported.
            if !node.assigned() {
                break;
            }
            let channel = SCAN_CHANNELS[usize::from(idx)];
            let mut writer = SightingBatchWriter::new(node.seq);
            let mut beacons = 0;
            for slot in world.on_channel(channel) {
                let net = world.hear(slot);
                if !node.hears(&net) {
                    continue;
                }
                beacons += 1;
                if !node.worth_reporting(&net) {
                    continue;
                }
                if !writer.push(&net.as_msg()) {
                    if flush_batch(&events, &mut node, &writer).await.is_err() {
                        return;
                    }
                    writer = SightingBatchWriter::new(node.seq);
                    // An empty batch always has room for one more record.
                    let _ = writer.push(&net.as_msg());
                }
            }
            if flush_batch(&events, &mut node, &writer).await.is_err() {
                return;
            }
            node.fold_dwell(channel, beacons);
            if let Some(deadline) = node.next_beat
                && tokio::time::Instant::now() >= deadline
            {
                if beat(&events, &mut node).await.is_err()
                    || listen(&events, &mut node).await.is_err()
                {
                    return;
                }
                node.next_beat = Some(next_beat_after(deadline, speed));
            }
        }
        // A completed sweep, whether or not a heartbeat went out along the way.
        node.hb_counter = node.hb_counter.wrapping_add(1);
    }
}

/// Push a heartbeat deadline forward by one [`ASSIGNED_BEAT_MS`], never behind
/// now — the same rule the firmware's `next_beat_after` holds, so a stalled node
/// catching up does not fire a burst of overdue beats.
fn next_beat_after(deadline: tokio::time::Instant, speed: f64) -> tokio::time::Instant {
    let next = deadline + scaled(u64::from(ASSIGNED_BEAT_MS), speed);
    let now = tokio::time::Instant::now();
    if next <= now { now + scaled(u64::from(ASSIGNED_BEAT_MS), speed) } else { next }
}

/// Send one heartbeat, carrying the node's current counter and held epoch.
///
/// The counter tracks completed sweeps or scans on its own, so it advances
/// whether or not this call goes out; this only ever reads it.
async fn beat(events: &mpsc::Sender<Uplink>, node: &mut SimNode) -> Result<(), ()> {
    // A node with its radio off has no PHY to read its rail and die through.
    let (vdd, die_temp) =
        if node.radio_off { (Vdd::NONE, DieTemp::NONE) } else { (node.vdd, node.die_temp) };
    // Capabilities are what tell the bridge and the host this is a node they can drive, so a
    // fleet without them is a fleet the planner ignores.
    let msg = Heartbeat {
        capabilities: Capabilities {
            version: node.version,
            trial: node.trial,
            radio_off: node.radio_off,
            ..Capabilities::here(Board::Esp32c5)
        },
        mac: node.mac,
        counter: node.hb_counter,
        epoch: node.epoch,
        // A simulated node's pending buffers never fill.
        wifi_refused: 0,
        ble_refused: 0,
        // A simulated node boots only by being started.
        reset_cause: ResetCause::PowerOn,
        vdd,
        die_temp,
        heap_free: node.heap_free,
        heap_used: SIM_HEAP - node.heap_free,
        heap_high_water: SIM_HEAP - node.heap_free + SIM_HEAP_PEAK,
        // A simulated bus loses nothing.
        bus: NodeBus::default(),
    };
    send_record(events, node.bus_slot, UpType::Heartbeat, &msg.encode()).await
}

/// Send what the node heard on each channel since its last `Listen`, if it dwelt on any, and
/// start its counts afresh, as the firmware does after every try.
async fn listen(events: &mpsc::Sender<Uplink>, node: &mut SimNode) -> Result<(), ()> {
    let mut body = [0; LISTEN_MAX];
    let Some(len) = node.listen.encode_into(node.mac, &mut body) else { return Ok(()) };
    node.listen.clear();
    send_record(events, node.bus_slot, UpType::Listen, &body[..len]).await
}

/// Sleep, adopting any assignment that arrives meanwhile.
///
/// The real node services the bus between dwells, so an assignment lands within a dwell of
/// its delivery. Adopting it mid-sleep is the same to the host.
async fn nap(
    duration: Duration,
    admin_rx: &mut mpsc::Receiver<SimCommand>,
    node: &mut SimNode,
    events: &mpsc::Sender<Uplink>,
) -> std::ops::ControlFlow<()> {
    nap_until(tokio::time::Instant::now() + duration, admin_rx, node, events).await
}

/// Sleep until a deadline, adopting any assignment that arrives meanwhile and answering
/// update records.
///
/// The primitive [`nap`] is a wrapper over. A node that boots a verified image returns
/// early, as the firmware's reboot leaves whatever it was doing.
async fn nap_until(
    deadline: tokio::time::Instant,
    admin_rx: &mut mpsc::Receiver<SimCommand>,
    node: &mut SimNode,
    events: &mpsc::Sender<Uplink>,
) -> std::ops::ControlFlow<()> {
    use std::ops::ControlFlow::{Break, Continue};
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => return Continue(()),
            received = admin_rx.recv() => match received {
                Some(SimCommand::Assign(assign)) => {
                    node.confirm();
                    node.apply(assign);
                }
                Some(SimCommand::Stop) => {
                    node.confirm();
                    node.stop();
                }
                Some(SimCommand::Confirm) => node.confirm(),
                Some(SimCommand::Recalibrate { host }) => {
                    node.confirm();
                    let answer = node.recalibrate(host).encode();
                    let sent =
                        send_record(events, node.bus_slot, UpType::Recalibrated, &answer).await;
                    if sent.is_err() {
                        return Break(());
                    }
                }
                // Off for the carrier's hold, missing whatever is sent meanwhile, then a fresh boot
                // of the image it runs, still on trial if it was.
                Some(SimCommand::PowerCycle) => {
                    tokio::time::sleep(POWER_OFF).await;
                    while admin_rx.try_recv().is_ok() {}
                    node.power_cycle();
                    return Continue(());
                }
                Some(SimCommand::Update(kind, body)) => {
                    let Some(status) = node.update(kind, &body) else { continue };
                    let verified = status.state == UpdateState::Verified;
                    let body = status.encode();
                    if !(verified && node.mute_verified)
                        && send_record(events, node.bus_slot, UpType::UpdateStatus, &body)
                            .await
                            .is_err()
                    {
                        return Break(());
                    }
                    if verified {
                        node.boot_verified();
                        return Continue(());
                    }
                }
                None => return Break(()),
            },
        }
    }
}

/// Send `writer`'s batch if it holds anything, advancing `node.seq` only once it is
/// delivered — the reason a dwell or scan that heard nothing sends no batch at all.
async fn flush_batch(
    events: &mpsc::Sender<Uplink>,
    node: &mut SimNode,
    writer: &SightingBatchWriter,
) -> Result<(), ()> {
    if writer.is_empty() {
        return Ok(());
    }
    send_record(events, node.bus_slot, UpType::Sightings, writer.as_bytes()).await?;
    node.seq = node.seq.wrapping_add(1);
    Ok(())
}

/// Put a record on the uplink. [`run_uplink`] stamps it.
async fn send_record(
    events: &mpsc::Sender<Uplink>,
    slot: Slot,
    kind: UpType,
    body: &[u8],
) -> Result<(), ()> {
    let body = FromNodeBody::from_slice(body).expect("a full batch fits the 1024-byte body");
    events.send(Uplink { slot, kind, body }).await.map_err(|_| ())
}

fn scaled(millis: u64, speed: f64) -> Duration {
    #[allow(clippy::cast_precision_loss)]
    let scaled = (millis as f64 / speed.max(f64::MIN_POSITIVE)).max(0.0);
    Duration::from_secs_f64(scaled / 1000.0)
}

/// The firmware's counters are `u32` and wrap at 2^32, not at `u32::MAX`.
/// Simulating the wrong modulus would drift the simulated clock a microsecond
/// per wrap away from the one host code actually has to cope with.
const WRAP: u128 = 1 << 32;

fn elapsed_us(started: tokio::time::Instant) -> u32 {
    u32::try_from(started.elapsed().as_micros() % WRAP).unwrap_or(0)
}

/// The pairing window as `Status` reports it: open, in whole seconds rounded up, until
/// `until`.
fn pair_window(until: Option<tokio::time::Instant>) -> PairWindow {
    let left = until.map(|until| until.saturating_duration_since(tokio::time::Instant::now()));
    match left.map(|left| left.as_millis().div_ceil(1000)) {
        Some(secs) if secs > 0 => {
            PairWindow::Open { secs: u16::try_from(secs).unwrap_or(u16::MAX) }
        }
        _ => PairWindow::Closed,
    }
}

fn elapsed_ms(started: tokio::time::Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis() % WRAP).unwrap_or(0)
}

/// A fake neighborhood, generated once and shared by every node — so two nodes
/// scanning the same channel really do see the same access point, which is what
/// makes cross-node deduplication testable.
#[derive(Debug)]
struct World {
    networks: Vec<Network>,
    /// How many times each network's slot has been heard, for turnover.
    heard: Vec<AtomicU32>,
    ble_chance: f64,
    sightings_per_address: Option<u32>,
}

impl World {
    fn new(config: &SimConfig) -> Self {
        let mut rng = Xorshift::new(config.seed);
        let securities = [
            Security::Open,
            Security::Wpa2Psk,
            Security::WpaWpa2Psk,
            Security::Wpa3Psk,
            Security::Wpa2Wpa3Psk,
        ];
        let networks: Vec<Network> = (0..config.wifi_networks)
            .map(|i| {
                let channel = SCAN_CHANNELS[rng.below(NUM_SCAN_CHANNELS.into())];
                Network {
                    bssid: rng.mac(),
                    ssid: format!("net-{i:03}"),
                    security: securities[rng.below(securities.len())],
                    channel,
                    rssi: -30 - i8::try_from(rng.below(60)).unwrap_or(0),
                    // Every fourth network is a Passpoint one, so both the
                    // with-trailer and without paths run on every capture.
                    ext: if i % 4 == 0 { OPEN_ROAMING.to_vec() } else { Vec::new() },
                }
            })
            .collect();
        let heard = networks.iter().map(|_| AtomicU32::new(0)).collect();
        Self {
            networks,
            heard,
            ble_chance: config.ble_chance,
            // Zero would turn every network over before it was heard at all; read it as
            // no turnover rather than divide by it.
            sightings_per_address: config.sightings_per_address.filter(|&n| n > 0),
        }
    }

    /// The slots holding the networks on a channel.
    fn on_channel(&self, channel: u8) -> impl Iterator<Item = usize> + '_ {
        (0..self.networks.len()).filter(move |&slot| self.networks[slot].channel == channel)
    }

    /// The network in `slot` as it is heard now, counting the hearing.
    ///
    /// With [`SimConfig::sightings_per_address`], every that-many hearings the slot holds a
    /// different device: the same channel, signal and name under a new address. The count
    /// is the world's, shared by the fleet, so it is the neighborhood that moves on rather
    /// than one node's view of it.
    fn hear(&self, slot: usize) -> Network {
        let network = &self.networks[slot];
        let Some(per_address) = self.sightings_per_address else { return network.clone() };
        let generation = self.heard[slot].fetch_add(1, Ordering::Relaxed) / per_address;
        if generation == 0 {
            return network.clone();
        }
        Network { bssid: moved(network.bssid, generation), ..network.clone() }
    }

    /// BLE advertisers use rotating private addresses, so every sighting is a
    /// new MAC and none of them ever dedup.
    fn ble_sighting(&self, rng: &mut Xorshift) -> Network {
        let bssid = rng.mac();
        let rssi = -40 - i8::try_from(rng.below(50)).unwrap_or(0);
        // Half of them carry a manufacturer identifier — 76, which a person can check
        // against the SIG company list — and a third a name, so every BLE trailer and
        // name path runs too.
        let trailer = BleTrailer {
            random: true,
            connectable: rng.below(2) == 0,
            mfgr: (rng.below(2) == 0).then_some(76),
        };
        let ssid =
            if rng.below(3) == 0 { format!("tag-{:02}", rng.below(100)) } else { String::new() };
        let mut ext = [0; BleTrailer::MAX];
        let len = trailer.encode(&mut ext);
        Network { bssid, ssid, security: Security::Ble, channel: 0, rssi, ext: ext[..len].to_vec() }
    }
}

/// The address a network's slot holds after its `generation`th turnover.
///
/// Mixed rather than counted, so consecutive devices in a slot look no more related than
/// any two real ones, and derived from the slot's first address rather than drawn from the
/// world's generator, so turning over cannot change the neighborhood a seed produces.
/// Locally administered, like every simulated address.
fn moved(bssid: Mac, generation: u32) -> Mac {
    let mut first = [0u8; 8];
    first[..6].copy_from_slice(&bssid);
    let v = mix(mix(u64::from_le_bytes(first)) ^ u64::from(generation)).to_le_bytes();
    [0x02, v[1], v[2], v[3], v[4], v[5]]
}

/// SplitMix64's finalizer: every input bit reaches every output bit.
const fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[derive(Debug, Clone)]
struct Network {
    bssid: Mac,
    ssid: String,
    security: Security,
    channel: u8,
    rssi: i8,
    /// The sighting's trailer, as bytes: the roaming consortium body for
    /// Wi-Fi, the encoded `BleTrailer` for BLE. Stored rendered so `as_msg`
    /// needs no kind-dependent logic of its own.
    ext: Vec<u8>,
}

/// The OpenRoaming roaming consortium triple, so a simulated Passpoint
/// neighborhood exercises the trailer the way a real one would.
const OPEN_ROAMING: [u8; 17] = [
    0x02, 0x55, //
    0x5A, 0x03, 0xBA, 0x00, 0x00, //
    0xBA, 0xA2, 0xD0, 0x00, 0x00, //
    0xBA, 0xA2, 0xD0, 0x20, 0x00,
];

impl Network {
    /// The observation a node would report about it.
    fn as_msg(&self) -> SightingMsg<'_> {
        SightingMsg {
            kind: if self.channel == 0 { RecordKind::Ble } else { RecordKind::Wifi },
            bssid: self.bssid,
            channel: self.channel,
            rssi: self.rssi,
            security: self.security,
            ssid: self.ssid.as_bytes(),
            ext: &self.ext,
        }
    }
}

/// Xorshift64*, so a seeded run is byte-for-byte reproducible.
#[derive(Debug)]
struct Xorshift(u64);

impl Xorshift {
    const fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    const fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { usize::try_from(self.next_u64() % n as u64).unwrap_or(0) }
    }

    #[allow(clippy::cast_precision_loss)]
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn mac(&mut self) -> Mac {
        let v = self.next_u64().to_le_bytes();
        // Locally administered and unicast, so simulated devices are
        // distinguishable from anything real.
        [0x02, v[1], v[2], v[3], v[4], v[5]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wartui_proto::ota::SECTOR;

    /// The capabilities in the heartbeat `node` sends now.
    async fn heartbeat_capabilities(node: &mut SimNode) -> Capabilities {
        let (tx, mut rx) = mpsc::channel(1);
        beat(&tx, node).await.expect("the channel is open");
        let Some(Uplink { body, .. }) = rx.recv().await else { panic!("a heartbeat record") };
        Heartbeat::decode(&body).expect("a valid heartbeat").capabilities
    }

    #[tokio::test(start_paused = true)]
    async fn sim_node_reports_trial_in_heartbeat_when_power_cycled_on_trial_image() {
        let mut node = SimNode::new(0, NODE_VERSION);
        node.trial = true;
        node.power_cycle();
        assert!(heartbeat_capabilities(&mut node).await.trial);
    }

    #[tokio::test(start_paused = true)]
    async fn sim_node_rolls_back_when_power_cycled_on_rejected_image() {
        let old = minor_behind(NODE_VERSION);
        let mut node = SimNode::new(0, NODE_VERSION);
        node.trial = true;
        node.rejecting = true;
        let due = Duration::from_secs(3);
        node.rollback = Some((old, tokio::time::Instant::now() + due));
        node.power_cycle();
        tokio::time::advance(due).await;
        node.roll_back_if_due();
        let capabilities = heartbeat_capabilities(&mut node).await;
        assert_eq!((capabilities.version, capabilities.trial), (old, false));
    }

    #[tokio::test(start_paused = true)]
    async fn sim_node_adopts_no_share_when_its_radio_is_off() {
        let mut node = SimNode::new(0, NODE_VERSION);
        node.radio_off = true;
        node.apply(Assign { epoch: 3, flags: 0, channels: ChannelPool::All.channels() });
        assert!(!node.assigned());
        assert_eq!(node.epoch, 0);
        assert!(heartbeat_capabilities(&mut node).await.radio_off);
    }

    /// Two sectors and a bit, so the upload ends on a partial sector.
    fn cache_image() -> (Vec<u8>, [u8; 32]) {
        use sha2::{Digest, Sha256};
        let bytes: Vec<u8> = (0..2 * SECTOR + 100).map(|i| (i % 251) as u8).collect();
        let sha256 = Sha256::digest(&bytes).into();
        (bytes, sha256)
    }

    async fn started() -> LinkHandle {
        let mut link = SimTransport::new(SimConfig { node_count: 1, ..SimConfig::default() })
            .start()
            .expect("starting the simulator");
        while !matches!(link.recv().await, Some(LinkEvent::Connected(_))) {}
        link
    }

    #[tokio::test(start_paused = true)]
    async fn sim_answers_identify_with_again_when_asked() {
        let mut link = started().await;
        let first = link.reached().copied().expect("the announcement's core");
        tokio::time::advance(Duration::from_secs(2)).await;
        link.send_bulk(HostToBridge::Identify).expect("queued");
        let again = loop {
            match link.recv().await {
                Some(LinkEvent::Again(core)) => break core,
                Some(LinkEvent::Connected(_)) => panic!("a repeat is not a new life"),
                Some(_) => {}
                None => panic!("the simulator stopped"),
            }
        };
        assert_eq!(again.mac, first.mac);
        assert!(again.uptime_ms >= 2_000, "the same life, later: {}", again.uptime_ms);
        assert_eq!(link.reached(), Some(&again));
    }

    fn cache_op(link: &LinkHandle, op: &Op<'_>) {
        let mut buf = [0u8; wartui_proto::radio_link::update::OP_MAX];
        let len = op.encode(&mut buf);
        let op = wartui_proto::link::UpdateOp::from_slice(&buf[..len]).expect("an op fits");
        link.send_urgent(HostToBridge::CacheImage(op)).expect("queued");
    }

    /// The cache's next status.
    async fn next_cache_status(link: &mut LinkHandle) -> UpdateStatus {
        loop {
            if let Some(LinkEvent::Message(BridgeToHost::CacheImage(bytes))) = link.recv().await
                && let Some(Op::Status(status)) = Op::decode(&bytes)
            {
                return status;
            }
        }
    }

    /// Upload `bytes` into the cache, until it reports them verified.
    async fn upload(link: &mut LinkHandle, bytes: &[u8], sha256: [u8; 32]) {
        let len = u32::try_from(bytes.len()).expect("a small image");
        cache_op(link, &Op::Begin { session: 1, len, sha256 });
        assert_eq!(next_cache_status(link).await.state, UpdateState::Receiving);
        let chunk = wartui_proto::bus::UPDATE_CHUNK;
        for (i, data) in bytes.chunks(chunk).enumerate() {
            let offset = u32::try_from(i * chunk).expect("a small image");
            cache_op(link, &Op::Chunk { session: 1, offset, data });
        }
        cache_op(link, &Op::Commit { session: 1 });
        while next_cache_status(link).await.state != UpdateState::Verified {}
    }

    /// Ask for the first chunk of the image tagged `image`, returning the bridge's answer.
    async fn first_chunk(link: &mut LinkHandle, image: u32) -> BridgeToHost {
        let slot = SimTransport::node_slot(0);
        let cmd =
            HostToBridge::ToNodeChunk { slot, id: 7, image, session: 9, offset: 0, len: 1024 };
        link.send_urgent(cmd).expect("queued");
        loop {
            match link.recv().await {
                Some(LinkEvent::Message(
                    answer @ (BridgeToHost::Delivered { id: 7 }
                    | BridgeToHost::Undelivered { id: 7, .. }),
                )) => return answer,
                Some(_) => {}
                None => panic!("the link closed"),
            }
        }
    }

    /// The status the bridge answers an update of its own image with, after sending it `op`.
    async fn update_answer(link: &mut LinkHandle, op: &Op<'_>) -> UpdateStatus {
        let mut buf = [0u8; wartui_proto::radio_link::update::OP_MAX];
        let len = op.encode(&mut buf);
        let op = wartui_proto::link::UpdateOp::from_slice(&buf[..len]).expect("an op fits");
        link.send_urgent(HostToBridge::Update(op)).expect("queued");
        loop {
            match link.recv().await {
                Some(LinkEvent::Message(BridgeToHost::Update(bytes))) => {
                    let Some(Op::Status(status)) = Op::decode(&bytes) else { panic!("a status") };
                    return status;
                }
                Some(LinkEvent::Message(BridgeToHost::Error { message }))
                    if message.as_str() != NO_GPS_RECEIVER =>
                {
                    panic!("refused with an error: {message}")
                }
                Some(_) => {}
                None => panic!("the link closed"),
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn sim_answers_update_with_status_when_it_holds_no_slot() {
        // As a P4 on a table with no slot to write: every refusal is a status.
        let mut link = started().await;
        let (bytes, sha256) = cache_image();
        let len = u32::try_from(bytes.len()).expect("a small image");
        let begin = update_answer(&mut link, &Op::Begin { session: 3, len, sha256 }).await;
        assert_eq!((begin.session, begin.state), (3, UpdateState::FlashError));
        let commit = update_answer(&mut link, &Op::Commit { session: 3 }).await;
        assert_eq!((commit.session, commit.state), (3, UpdateState::Idle));
        let abort = update_answer(&mut link, &Op::Abort { session: 3 }).await;
        assert_eq!((abort.session, abort.state, abort.next_offset), (3, UpdateState::Idle, 0));
    }

    /// The digest the bridge's `Ready` names before an update.
    const RUNNING: [u8; DIGEST_LEN] = [0x22; DIGEST_LEN];

    /// A P4 app image of a sector and a bit, as `appended_digest` reads one: a header, one
    /// segment, the checksum's padding and the digest. Its bytes, their SHA-256 and the digest.
    fn bridge_image() -> (Vec<u8>, [u8; 32], [u8; DIGEST_LEN]) {
        use sha2::{Digest, Sha256};
        let len: u32 = 4_200;
        let mut bytes = vec![0u8; 24];
        bytes[0] = 0xE9;
        bytes[1] = 1;
        bytes[23] = 1;
        bytes.extend_from_slice(&0x4200_0020u32.to_le_bytes());
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend((0..len).map(|i| (i % 251) as u8));
        // The checksum byte ends a 16-byte block.
        bytes.resize(bytes.len() + 15 - bytes.len() % 16, 0);
        bytes.push(0xEF);
        let digest: [u8; DIGEST_LEN] = Sha256::digest(&bytes).into();
        bytes.extend_from_slice(&digest);
        let sha256 = Sha256::digest(&bytes).into();
        (bytes, sha256, digest)
    }

    /// A simulator whose bridge takes updates and boots `boots`, announcing `version` first.
    fn updating(boots: SimBoot, version: Version, aborts: Option<Arc<AtomicU32>>) -> LinkHandle {
        let update = SimBridgeUpdate { running: RUNNING, boots, aborts };
        let config = SimConfig {
            node_count: 1,
            bridge_version: version,
            bridge_update: Some(update),
            ..SimConfig::default()
        };
        SimTransport::new(config).start().expect("starting the simulator")
    }

    /// Send `bytes` as the bridge's own image in session 1, until it reports them verified.
    async fn send_image(link: &mut LinkHandle, bytes: &[u8], sha256: [u8; 32]) {
        let len = u32::try_from(bytes.len()).expect("a small image");
        let begin = update_answer(link, &Op::Begin { session: 1, len, sha256 }).await;
        assert_eq!(begin.state, UpdateState::Receiving);
        let chunk = wartui_proto::bus::UPDATE_CHUNK;
        for (i, data) in bytes.chunks(chunk).enumerate() {
            let offset = u32::try_from(i * chunk).expect("a small image");
            update_op(link, &Op::Chunk { session: 1, offset, data });
        }
        while update_answer(link, &Op::Commit { session: 1 }).await.state != UpdateState::Verified {
        }
    }

    /// Queue `op` for the bridge's own image.
    fn update_op(link: &LinkHandle, op: &Op<'_>) {
        let mut buf = [0u8; wartui_proto::radio_link::update::OP_MAX];
        let len = op.encode(&mut buf);
        let op = wartui_proto::link::UpdateOp::from_slice(&buf[..len]).expect("an op fits");
        link.send_urgent(HostToBridge::Update(op)).expect("queued");
    }

    /// The next `Ready`'s core and whether it began a new life, readable or not.
    async fn next_ready(link: &mut LinkHandle) -> (LinkEvent, BridgeCore) {
        loop {
            let event = link.recv().await.expect("the simulator runs");
            if let Some((core, _)) = event.ready() {
                return (event, core);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn sim_bridge_boots_sent_image_when_update_is_installed() {
        let mut link = updating(SimBoot::Sent, minor_behind(BRIDGE_VERSION), None);
        let (_, first) = next_ready(&mut link).await;
        assert_eq!(first.image, Some(RUNNING));
        let (bytes, sha256, digest) = bridge_image();
        send_image(&mut link, &bytes, sha256).await;
        update_op(&link, &Op::Install { session: 1 });

        let (event, core) = next_ready(&mut link).await;
        let LinkEvent::Connected(info) = event else { panic!("a new life: {event:?}") };
        assert_eq!(
            (info.image, info.version, info.trial),
            (Some(digest), BRIDGE_VERSION, Trial::OnTrial)
        );
        assert_eq!(core.uptime_ms, 0);
        // The next host frame confirms it.
        link.send_bulk(HostToBridge::Identify).expect("queued");
        let (event, core) = next_ready(&mut link).await;
        assert!(matches!(event, LinkEvent::Again(_)), "{event:?}");
        assert_eq!((core.image, core.trial), (Some(digest), Trial::Settled));
    }

    #[tokio::test(start_paused = true)]
    async fn sim_bridge_boots_old_image_when_configured_to_roll_back() {
        let before = minor_behind(BRIDGE_VERSION);
        let mut link = updating(SimBoot::RolledBack, before, None);
        next_ready(&mut link).await;
        let (bytes, sha256, _) = bridge_image();
        send_image(&mut link, &bytes, sha256).await;
        update_op(&link, &Op::Install { session: 1 });

        let (event, core) = next_ready(&mut link).await;
        assert!(matches!(event, LinkEvent::Connected(_)), "a new life: {event:?}");
        assert_eq!((core.image, core.version, core.trial), (Some(RUNNING), before, Trial::Settled));
    }

    #[tokio::test(start_paused = true)]
    async fn sim_bridge_announces_incompatible_when_version_is_another_major() {
        let older = Version::new(BRIDGE_VERSION.major - 1, 0, 0);
        let aborts = Arc::new(AtomicU32::new(0));
        let mut link = updating(SimBoot::Sent, older, Some(Arc::clone(&aborts)));
        let (event, core) = next_ready(&mut link).await;
        assert!(matches!(event, LinkEvent::Incompatible { fresh: true, .. }), "{event:?}");
        assert!(!core.compatible());
        assert_eq!(link.incompatible(), Some(core), "its sends take the frozen messages alone");
        assert!(link.send_bulk(HostToBridge::GetStatus).is_err());
        // An answer to an `Identify` is the same life, still unread.
        link.send_bulk(HostToBridge::Identify).expect("queued");
        let (event, _) = next_ready(&mut link).await;
        assert!(matches!(event, LinkEvent::Incompatible { fresh: false, .. }), "{event:?}");
        // A session it is told to drop counts.
        let (bytes, sha256, _) = bridge_image();
        let len = u32::try_from(bytes.len()).expect("a small image");
        update_answer(&mut link, &Op::Begin { session: 1, len, sha256 }).await;
        update_answer(&mut link, &Op::Abort { session: 1 }).await;
        assert_eq!(aborts.load(Ordering::Relaxed), 1);

        send_image(&mut link, &bytes, sha256).await;
        update_op(&link, &Op::Install { session: 1 });
        let (event, core) = next_ready(&mut link).await;
        assert!(matches!(event, LinkEvent::Connected(_)), "compatible now: {event:?}");
        assert_eq!(core.version, BRIDGE_VERSION);
        assert_eq!(link.incompatible(), None);
        // Its nodes reach the host once it is compatible.
        while !matches!(link.recv().await, Some(LinkEvent::Message(BridgeToHost::FromNode { .. })))
        {
        }
    }

    #[tokio::test(start_paused = true)]
    async fn sim_bridge_refuses_update_when_no_update_is_configured() {
        let mut link = started().await;
        assert_eq!(link.reached().and_then(|core| core.image), None, "it names no image");
        let (bytes, sha256, _) = bridge_image();
        let len = u32::try_from(bytes.len()).expect("a small image");
        let begin = update_answer(&mut link, &Op::Begin { session: 1, len, sha256 }).await;
        assert_eq!(begin.state, UpdateState::FlashError);
    }

    #[tokio::test(start_paused = true)]
    async fn sim_delivers_tonodechunk_after_verified_upload() {
        let mut link = started().await;
        let (bytes, sha256) = cache_image();
        upload(&mut link, &bytes, sha256).await;
        let answer = first_chunk(&mut link, wartui_proto::link::image_tag(&sha256)).await;
        assert_eq!(answer, BridgeToHost::Delivered { id: 7 });
        // The node read it: it holds no session 9, and says so.
        loop {
            if let Some(LinkEvent::Message(BridgeToHost::FromNode { kind, body, .. })) =
                link.recv().await
                && kind == UpType::UpdateStatus.as_u8()
            {
                let status = UpdateStatus::decode(&body).expect("a status");
                assert_eq!((status.session, status.state), (9, UpdateState::Idle));
                return;
            }
        }
    }
}
