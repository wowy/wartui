//! The fleet engine: a pure synchronous state machine.
//!
//! [`FleetEngine::handle`] reads no clock, touches no socket and opens no file. Inputs arrive as
//! [`Event`]s stamped by the caller, and effects return as an [`ActionBatch`]. So the engine cannot
//! block on the link, and tests run it against a simulated clock.
//!
//! A node is known by its node-bus slot. Every frame it sends carries the slot, and only its
//! heartbeat carries its MAC, so a sighting batch is filed the moment it arrives, before any
//! heartbeat. Nodes do not move while powered, so a slot holds one board until the carrier's next
//! power cycle; a heartbeat naming another MAC from a slot is another board after one, and the
//! slot starts afresh ([`NodeState::mac`]).
//!
//! The P4 decides what each node scans and sends it (`wartui_proto::fleet`). The engine mirrors
//! the plan the P4 reports and reads each heartbeat's epoch against it, so the view shows which
//! nodes hold their share (`scan.rs`).
//!
//! A node counts as gone on the first `Status` that shows its slot absent from the bus, within
//! about a poll of losing power, until its next heartbeat ([`FleetEngine::on_bus`]). The
//! heartbeat timeout is the backstop for a node that still answers the bus but has stopped
//! heartbeating: its bus re-arm runs in an interrupt, so a hung main loop still answers. Both
//! mirror the P4's own membership rule.
//!
//! A run starts the P4 scanning Wi-Fi, with or without Bluetooth as the run picked at its start
//! ([`EngineConfig::start_bluetooth`]), and the P4 picks the node that scans it, unless a host
//! source has taken the run's Bluetooth (`scan.rs`).
//!
//! A receiver on the host beside the fleet reaches the engine as [`Event::Source`] and
//! [`Event::SourceState`], drained from its feed by the runtime (`source.rs`). Its sightings are
//! deduplicated in a table of its own (`dedup.rs`), and the fleet's in no host table.
//!
//! [`Command::StopScan`] asks the P4 to idle every node.
//! [`Command::StartWithoutFix`] ends a run's wait for a GPS fix.
//! [`Command::SetPool`] asks the bridge to hold a new pool, which its next `Status` brings back.
//! [`Command::SetPlanner`] does the same for the planner and its sparse node count.
//! [`Command::SetExcludedSsids`] changes which Wi-Fi networks are never captured.
//! [`Command::PowerCycle`] asks the bridge's carrier to switch one node off and on, and the answer
//! reaches the operator as [`Snapshot::power_answer`]. The engine asks the same itself, once per
//! node per run, for a node its `Listen` records show deaf on a channel (`deaf.rs`), in the batch
//! of the record that showed it, so the ask is ordered against heartbeats as a command is.
//! [`Command::SetFanDuty`] sets the carrier's lid fan, whose duty the bridge keeps.
//! [`Command::SetWardriveEsp`] sets whether a phone may link to the bridge as a WardriveESP
//! board, which the bridge keeps too.
//! [`Command::FormatSd`] asks the bridge to format its microSD card, and the answer reaches the
//! operator as [`Snapshot::sd_answer`], as a power-cycle's does.
//! [`Command::SetSdLog`] sets whether the bridge logs to that card, and [`Command::SetSdSpeed`]
//! the card's bus clock, which the bridge keeps too.
//! [`Command::OpenPairing`] opens the bridge's Bluetooth pairing window, and
//! [`Command::ClearBonds`] has it forget every bond it keeps.
//! [`Command::SetGpsRate`] sets the bridge GPS receiver's rate, and [`Command::SetGpsSky`] whether
//! the view wants the sky view's sentences. The receiver sends them while the view wants them or
//! the run waits for a fix ([`FleetEngine::gps_sky`]), so the log can say why a fix is slow. The
//! host keeps both settings and writes them with every status poll.
//!
//! The bridge receiver's navigation database is dumped while it holds a fix and written back at
//! its next power-up (`aid.rs`). The runtime reads and writes the file: [`AidEvent`] brings the
//! saved database and the receiver's aiding replies in, and [`ActionBatch::gps_aid`] asks for a
//! save. A batch carries at most one write for the receiver, since the bridge holds one.
//!
//! **An incompatible bridge is reached, and not served.** A `Ready` whose rest this host did not
//! read ([`LinkEvent::Incompatible`]) shares only the frozen core: the link is down for a capture,
//! the previous life's [`BridgeInfo`] goes, and the engine sends, polls and records nothing until
//! a `Connected` restores normal service. The scan mode and the GPS receiver's settings it holds
//! are asked again then; any other command issued meanwhile is dropped, since a command only asks
//! and the engine holds no record of it. It keeps the bridge's core for the view to name the fault
//! ([`Snapshot::incompatible`]).
//!
//! **A capture asks for its own end once.** A host sample after a write found the disk full, or
//! else one with less than [`RESERVE`](crate::space::RESERVE) free, sets
//! [`ActionBatch::stop`], and the runtime ends the capture as a quit does. A run already ending
//! ([`FleetEngine::end`]) is given no reason, since somebody else ended it.
//!
//! `tracing` is the engine's one side channel. It logs each fall behind the bridge and each
//! catch-up, with the pair of bridge stamps that decided it ([`FleetEngine::note_arrival`]). Those
//! stamps are stored nowhere else, so without the log a lag spike cannot be explained. It also
//! logs each node joining, leaving, returning and restarting, so a log alone tells a run's story.

mod aid;
mod config;
mod deaf;
mod dedup;
mod event;
mod lag;
mod node;
mod rx;
mod scan;
mod snapshot;
mod source;

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use wartui_bridge::{BridgeCore, BridgeInfo, DisconnectCause, LinkEvent};
use wartui_proto::bus::{NodeBoard, Slot, SlotLabel};
use wartui_proto::fleet::{Report, ScanMode, Share};
use wartui_proto::link::{
    BridgeToHost, GPS_BUS_REFUSED, GPS_RECEIVER_ANSWERED, HostToBridge, NO_GPS_RECEIVER,
};
use wartui_proto::mac::{self, Mac};
use wartui_proto::plan::{ChannelPool, NUM_SCAN_CHANNELS, PlanSettings};

pub use aid::{
    ACK_WAIT, AidAction, AidEvent, DUMP_AFTER_FIX, DUMP_EVERY, DUMP_GIVE_UP, DUMP_QUIET, PACK_MAX,
    POSITION_ACC_M, TIME_ACC,
};
pub use config::{EngineConfig, SEND_TIMEOUT};
pub use deaf::{
    DEAF_FLOOR_2GHZ, DEAF_FLOOR_5GHZ, DEAF_MIN_DWELLS, DEAF_MIN_FRAMES, DEAF_QUIET_DWELLS,
    DEAF_QUIET_FRAMES, DeafCycle, DeafTally, DeafTier, Judged, PairTally, Verdict, tier, verdict,
};
pub use dedup::{HOST_DEDUP_ADDRESSES, HOST_DEDUP_NAMES, HOST_DEDUP_REFRESH};
pub use event::{
    ActionBatch, Command, Event, HostSample, Now, StopReason, StorePeaks, StoreStats, WriteFailure,
};
pub use lag::{BEHIND_BLUETOOTH_US, BEHIND_USB_US, behind_us};
pub use node::NodeState;
pub use scan::{BLUETOOTH_RETAKE, BLUETOOTH_WAIT_LIMIT, FIX_WAIT};
pub use snapshot::{
    BridgeStatus, Counters, NO_CARRIER, NodeView, PlatformView, PowerAnswer, SdAnswer, Snapshot,
    SourceView, TailEntry, WifiBandEstimates, board_text, nodes_restarted_text, power_cycled_text,
    sd_formatted_text,
};

pub(crate) use node::supply_dropped_from;
pub(crate) use rx::advance_since_boot;

use crate::aid::AidFiles;
use crate::distinct::Distinct;
use crate::health::Health;
use crate::position::PositionChain;
use crate::record::{
    BridgeStatusSeen, CaptureSettings, HostStatus, Record, SourceId, SourceKind, SourceSeen,
};
use crate::space::RESERVE;
use crate::ubx;
use crate::wifi_band::{WifiBand, wifi_band};
use rx::FromNode;
use scan::{HandOver, Startup};
use source::HostSource;

/// The fleet's state and the rules that advance it.
#[derive(Debug)]
pub struct FleetEngine {
    config: EngineConfig,
    nodes: BTreeMap<Slot, NodeState>,
    bridge: Option<BridgeInfo>,
    /// Whether this bridge life last said no GPS receiver answers on its port
    /// ([`NO_GPS_RECEIVER`], or [`GPS_BUS_REFUSED`]). Cleared when it says the receiver answered
    /// ([`GPS_RECEIVER_ANSWERED`]), and on every connect and disconnect.
    bridge_lacks_gps: bool,
    /// The core of the bridge reached, while its last `Ready` went unread: another major, or a
    /// rest that did not decode. Cleared on a `Connected` or a `Disconnected`.
    incompatible: Option<BridgeCore>,
    link_up: bool,
    /// When the link last came up, `None` while down ([`Self::note_departures`]).
    link_up_since: Option<Instant>,
    link_error: Option<String>,
    /// What the transport knew of why the link last went down. `None` while up.
    link_cause: Option<DisconnectCause>,
    counters: Counters,
    tail: VecDeque<TailEntry>,
    unique_wifi: Distinct,
    unique_wifi_2_4: Distinct,
    unique_wifi_5: Distinct,
    unique_wifi_6: Distinct,
    unique_ble: Distinct,
    /// Wi-Fi sightings recorded per entry of [`SCAN_CHANNELS`], indexed like the table, for the
    /// view's channel histogram. Index 13 (channel 14) is never dealt, so it stays 0.
    ///
    /// [`SCAN_CHANNELS`]: wartui_proto::plan::SCAN_CHANNELS
    wifi_by_channel: [u64; NUM_SCAN_CHANNELS as usize],
    bridge_status: Option<BridgeStatus>,
    /// The bridge's drop count when this host attached, subtracted from later readings.
    dropped_baseline: Option<u32>,
    last_status_poll: Option<Instant>,
    started_at_ms: i64,
    /// The channel pool the bridge's last `Status` reported, kept across a disconnect. `None`
    /// until the first.
    pool: Option<ChannelPool>,
    /// The planner and sparse node count the bridge's last `Status` reported, kept across a
    /// disconnect like [`Self::pool`]. `None` until the first.
    planner: Option<PlanSettings>,
    /// The mode the bridge last reported, in a `Status` or a `Fleet` report, kept across a
    /// disconnect like [`Self::pool`]. `None` until the first.
    scan: Option<ScanMode>,
    /// The slot the bridge's planner gave the Bluetooth scan, as its last `Status` reported it,
    /// kept across a disconnect like [`Self::pool`]. `None` for no node, and until the first.
    ble_slot: Option<Slot>,
    /// The bridge's plan, from its last `Fleet` report. `None` on each connection until one
    /// arrives, since a plan is the bridge life's that sent it.
    fleet: Option<Report>,
    /// Each slot's share as the last `Fleet` report of any connection gave it, which
    /// [`Self::record_share_changes`] compares the next report against.
    recorded_shares: BTreeMap<Slot, Share>,
    /// Where this run stands on starting the scan ([`EngineConfig::auto_start`]).
    startup: Startup,
    /// The scan this run wants, with Bluetooth when `true`: set by every start the engine sends,
    /// and cleared by [`Command::StopScan`]. `None` for an engine that starts nothing, or a fleet
    /// the operator stopped. A P4 reporting stopped while it is `Some` is started again.
    wanted: Option<bool>,
    /// A `Status` has arrived on this connection, cleared on each connect. The first after a
    /// reconnect sets [`Self::wanted`] from the P4's mode rather than asking for it again.
    status_seen: bool,
    /// The run holds its first start for a GPS fix ([`EngineConfig::wait_for_fix`]). Cleared once
    /// a receiver has held one for [`FIX_WAIT`], on [`Command::StartWithoutFix`], and on
    /// [`Command::StopScan`].
    fix_wait: bool,
    /// The first tick of the wait for a GPS fix, which the log's wait times count from. `None`
    /// before it and once the gate opens.
    fix_wait_since: Option<Instant>,
    /// When the wait last logged what the bridge's receiver sees ([`scan::SEARCH_LOG_EVERY`]).
    /// `None` until the first such line.
    searched_at: Option<Instant>,
    /// The receiver's run of fix reports the last tick saw ([`PositionChain::fix_run`]), and the
    /// monotonic instant a tick first saw it. `None` while no receiver holds a fix.
    fix_run: Option<(i64, Instant)>,
    /// The previous frame's bridge stamp and the host instant it was handled, to tell live reading
    /// from a backlog ([`Self::note_arrival`]). `None` until the first frame since start or the
    /// last connect or disconnect.
    last_arrival: Option<(u32, Instant)>,
    /// How far behind the bridge this host is reading, in microseconds. Zero while the link is
    /// read live, climbing while frames arrive faster than wall-clock time allows. Zero on start
    /// and every connect or disconnect ([`Self::note_arrival`] has why).
    backlog_lag_us: u64,
    /// The largest [`Self::backlog_lag_us`] measured since the last [`Event::HostSample`].
    lag_peak_us: u64,
    /// When the current measured spell behind the bridge began. `None` while live. Bounds the log
    /// lines of [`Self::note_arrival`].
    behind_since: Option<Instant>,
    /// The largest lag measured during the spell [`Self::behind_since`] opened.
    behind_peak_us: u64,
    /// The bridge's last answer to a power-cycle.
    power_answer: Option<PowerAnswer>,
    /// The bridge's last answer to a format of its microSD card.
    sd_answer: Option<SdAnswer>,
    /// The host's own health from the latest [`Event::HostSample`], its charge checked as
    /// [`Self::on_host_sample`] records it. Every field `None` before the first.
    host: Health,
    /// The free space of the latest [`Event::HostSample`]. `None` before the first.
    free_bytes: Option<u64>,
    /// The run is ending, whoever asked ([`Self::end`]).
    ending: bool,
    /// Why the capture asked to end itself. Once set, it stands.
    stopping: Option<StopReason>,
    /// The bridge receiver's aiding: its database dumped and replayed (`aid.rs`).
    aid: aid::Aid,
    /// The receivers on the host beside the fleet ([`EngineConfig::sources`]), by id.
    sources: BTreeMap<SourceId, HostSource>,
    /// Who has the run's Bluetooth, in a run started with it whose configuration names a host
    /// source that may take it. `None` leaves it with the fleet.
    hand_over: Option<HandOver>,
}

impl FleetEngine {
    /// Applied host settings for capture provenance. Radio adoption is recorded independently.
    #[must_use]
    pub fn capture_settings(&self) -> CaptureSettings {
        CaptureSettings {
            pool: self.pool,
            planner: self.planner,
            mode: self.scan,
            record_raw: self.config.record_raw,
            // The bridge's receiver is built for every run, so it counts only while a bridge is
            // connected.
            gps: self.config.position.host_receiver().is_some()
                || (self.bridge_connected() && self.config.position.bridge_receiver().is_some()),
            gps_max_age: self.config.position.max_age(),
            ble_slot: self.ble_slot,
            ble_node: self
                .ble_slot
                .and_then(|slot| self.nodes.get(&slot))
                .and_then(|node| node.mac),
        }
    }
    /// Start an engine. `now` fixes the session's start time.
    #[must_use]
    pub fn new(config: EngineConfig, now: Now) -> Self {
        Self {
            nodes: BTreeMap::new(),
            bridge: None,
            bridge_lacks_gps: false,
            incompatible: None,
            link_up: false,
            link_up_since: None,
            link_error: None,
            link_cause: None,
            counters: Counters::default(),
            tail: VecDeque::new(),
            unique_wifi: Distinct::new(),
            unique_wifi_2_4: Distinct::new(),
            unique_wifi_5: Distinct::new(),
            unique_wifi_6: Distinct::new(),
            unique_ble: Distinct::new(),
            wifi_by_channel: [0; NUM_SCAN_CHANNELS as usize],
            bridge_status: None,
            dropped_baseline: None,
            last_status_poll: None,
            started_at_ms: now.unix_ms,
            pool: None,
            planner: None,
            scan: None,
            ble_slot: None,
            fleet: None,
            recorded_shares: BTreeMap::new(),
            startup: if config.auto_start { Startup::AwaitingStatus } else { Startup::Done },
            wanted: None,
            status_seen: false,
            fix_wait: config.auto_start && config.wait_for_fix,
            fix_wait_since: None,
            searched_at: None,
            fix_run: None,
            last_arrival: None,
            // Caught up, as on `Connected`.
            backlog_lag_us: 0,
            lag_peak_us: 0,
            behind_since: None,
            behind_peak_us: 0,
            power_answer: None,
            sd_answer: None,
            host: Health::default(),
            free_bytes: None,
            ending: false,
            stopping: None,
            aid: aid::Aid::default(),
            sources: source::host_sources(&config.sources),
            hand_over: source::hand_over(&config),
            config,
        }
    }

    fn note_wifi_band(&mut self, bssid: &Mac, freq_mhz: Option<i64>) {
        match wifi_band(freq_mhz) {
            Some(WifiBand::Ghz2_4) => self.unique_wifi_2_4.insert(bssid),
            Some(WifiBand::Ghz5) => self.unique_wifi_5.insert(bssid),
            Some(WifiBand::Ghz6) => self.unique_wifi_6.insert(bssid),
            None => {}
        }
    }

    /// Advance the state machine. No I/O and no clock reads.
    pub fn handle(&mut self, event: Event, now: Now) -> ActionBatch {
        let mut batch = ActionBatch::default();
        match event {
            Event::Tick => self.on_tick(now, &mut batch),
            Event::Command(command) => {
                let stop = command == Command::StopScan;
                self.on_command(command, now, &mut batch);
                if stop {
                    self.refresh_aid_on_stop(now, &mut batch);
                }
            }
            Event::HostSample(sample) => self.on_host_sample(sample, now, &mut batch),
            Event::Source { id, sightings, dropped, refused } => {
                self.on_source(id, sightings, (dropped, refused), now, &mut batch);
            }
            Event::SourceState { id, state } => self.on_source_state(id, state, now, &mut batch),
            Event::GpsAid(AidEvent::Loaded(file)) => self.on_aid_loaded(file),
            Event::GpsAid(AidEvent::Heard(replies)) => {
                if self.config.gps_aid.is_some() {
                    self.on_aid_heard(replies, now, &mut batch);
                }
            }
            Event::Link(LinkEvent::Connected(info)) => {
                batch.records.push(Record::Bridge(crate::record::BridgeSeen {
                    mac: info.mac,
                    fw_version: info.fw_version.clone(),
                    node_board: info.node_board,
                }));
                // Sent at each connect, as the bridge's row is: the store may drop a record or
                // lose a batch, and `INSERT OR IGNORE` keeps the first `first_seen`.
                batch.records.push(Record::Source(SourceSeen {
                    id: SourceId::FLEET,
                    kind: SourceKind::Fleet,
                    radio: None,
                    name: "fleet".to_owned(),
                    capabilities: info.fw_version.clone(),
                    at_ms: now.unix_ms,
                }));
                self.bridge = Some(info);
                self.incompatible = None;
                // A new life. The P4 repeats its GPS fault right after `Ready`.
                self.bridge_lacks_gps = false;
                self.link_up = true;
                self.link_up_since = Some(now.mono);
                self.link_error = None;
                self.link_cause = None;
                self.forget_bus();
                self.aid.on_link_change();
                self.lose_deaf_answers();
                // Start caught up. Every record from here on was produced after this connection
                // began: the bridge queues nothing for an absent host and clears its queue when one
                // connects, and the transport drops what was already past that queue, which
                // decodes ahead of `Ready` (`wartui_bridge`'s `gate`).
                self.reset_arrivals();
                // A new connection means a new baseline, whether or not the bridge rebooted.
                self.dropped_baseline = None;
                self.on_connected_scan(&mut batch);
                // Poll now: there is no status yet, and a restarted bridge's GPS receiver has
                // forgotten its rate.
                self.poll_bridge(now, &mut batch);
            }
            Event::Link(LinkEvent::Disconnected { reason, cause }) => {
                self.incompatible = None;
                self.link_up = false;
                self.bridge_lacks_gps = false;
                self.link_up_since = None;
                self.link_error = Some(reason);
                self.link_cause = Some(cause);
                self.forget_bus();
                self.aid.on_link_change();
                self.lose_deaf_answers();
                self.reset_arrivals();
            }
            // Reached, and not usable for a capture: no `BridgeInfo`, and the link stays down for
            // everything that gates on it.
            Event::Link(LinkEvent::Incompatible { core, .. }) => {
                if self.incompatible.is_none() {
                    tracing::warn!(
                        mac = %mac::full(&core.mac),
                        version = %core.version,
                        standing = ?core.standing,
                        "the device shares only the frozen core with this host"
                    );
                }
                self.incompatible = Some(core);
                self.bridge = None;
                self.bridge_lacks_gps = false;
                self.link_up = false;
                self.link_up_since = None;
                self.link_error = None;
                self.link_cause = None;
                self.forget_bus();
                self.aid.on_link_change();
                self.lose_deaf_answers();
                self.reset_arrivals();
            }
            // Counted only while the link is up. Ahead of a connection's first `Ready`, or after
            // an unread one, the bytes are leftovers from before the connection: in the CH343's or
            // the tty's buffer, or past the C6 before a central subscribed. The transports still
            // report them, since the wait for `Ready` reads them as firmware from another tree.
            // A bridge's bootloader log after a reset mid-run over USB still counts: the CH343
            // holds the connection through it.
            Event::Link(LinkEvent::Garbled(_)) => {
                if self.link_up {
                    self.counters.garbled += 1;
                }
            }
            // The same life answering an `Identify` again: nothing the engine follows changed.
            Event::Link(LinkEvent::Again(_)) => {}
            Event::Link(LinkEvent::Message(msg)) => self.on_message(&msg, now, &mut batch),
        }
        // Toward a bridge this host cannot read, nothing goes out. The wants the engine holds
        // survive and are asked again once a `Connected` restores the link: the scan mode, through
        // the `Status` its poll brings, and the GPS receiver's rate and sky, written with that
        // poll. Every other command only asks, and the engine believes what the next `Status`
        // reports, so one issued now is dropped.
        if self.incompatible.is_some() {
            for cmd in batch.urgent.drain(..).chain(batch.bulk.drain(..)) {
                tracing::debug!(?cmd, "dropped a command toward a device this host cannot read");
            }
        }
        batch
    }

    /// Record the runtime's sample, this engine's counters and the lag peak, which then resets.
    fn on_host_sample(&mut self, sample: HostSample, now: Now, batch: &mut ActionBatch) {
        let health = Health {
            // Checked here because any front end supplies it, a phone's included. Past 100 it is
            // not a charge, so it is taken as unknown rather than clamped.
            battery_pct: sample.health.battery_pct.filter(|pct| *pct <= 100),
            ..sample.health
        };
        self.host = health;
        let c = &self.counters;
        batch.records.push(Record::HostStatus(HostStatus {
            at_ms: now.unix_ms,
            frames: c.frames,
            duplicate_batches: c.duplicate_batches,
            garbled: c.garbled,
            undecodable: c.undecodable,
            incompatible: c.incompatible,
            lag_peak_us: std::mem::take(&mut self.lag_peak_us),
            store_written: sample.store.written,
            store_dropped: sample.store.lost(),
            store_queue_peak: sample.peaks.queue,
            store_commit_peak_us: sample.peaks.commit_us,
            throttled: health.throttled,
            soc_temp_mc: health.soc_temp_mc,
            battery_mv: health.battery_mv,
            battery_ma: health.battery_ma,
            battery_pct: health.battery_pct,
        }));
        self.free_bytes = sample.free_bytes;
        self.resend_source_rows(batch);
        self.check_space(sample, batch);
    }

    /// Ask for the capture's end, once, when the disk holding it is nearly or wholly full.
    fn check_space(&mut self, sample: HostSample, batch: &mut ActionBatch) {
        if !self.drives_capture() || self.ending || self.stopping.is_some() {
            return;
        }
        // The failed write first: rows are lost already, so the disk is full and not nearly so,
        // whatever the figure reads.
        let reason = match (sample.store.failure, sample.free_bytes) {
            (Some(WriteFailure::Full), _) => StopReason::DiskFull,
            (_, Some(free)) if free < RESERVE => StopReason::LowSpace { free },
            _ => return,
        };
        tracing::warn!(?reason, "ending the capture: its disk is out of room");
        self.stopping = Some(reason);
        batch.stop = Some(reason);
    }

    /// The run is ending, whoever asked. No later sample gives it a reason of its own.
    pub fn end(&mut self) {
        self.ending = true;
    }

    /// Why the capture asked to end itself ([`ActionBatch::stop`]), if it did.
    #[must_use]
    pub const fn stopping(&self) -> Option<StopReason> {
        self.stopping
    }

    fn on_tick(&mut self, now: Now, batch: &mut ActionBatch) {
        self.note_departures(now);
        self.check_fix_wait(now, batch);
        self.settle_bluetooth(now, batch);
        let due = self
            .last_status_poll
            .is_none_or(|last| now.mono.duration_since(last) >= self.config.status_interval);
        if due && self.link_up {
            self.poll_bridge(now, batch);
        }
        if self.aid.rate_pending {
            self.write_gps_rate(now, batch);
        }
        // After the rate, so it goes first and aiding waits out the gap behind it.
        self.tick_aid(now, batch);
    }

    /// Forget what the bridge said about the bus: one met again may have restarted, so heartbeats
    /// alone decide until its next `Status`.
    fn forget_bus(&mut self) {
        for node in self.nodes.values_mut() {
            node.off_bus = false;
        }
    }

    /// Log every node that has left the fleet, once, with why: off the bus, or silent past the
    /// topology timeout.
    ///
    /// The P4 has dropped such a node from its plan already. Waits until the link has been up a
    /// whole timeout:
    /// an outage silences every node at once, and until heartbeats flow again after a reconnect,
    /// a live node looks a whole timeout silent.
    fn note_departures(&mut self, now: Now) {
        let settled = self
            .link_up_since
            .is_some_and(|since| now.mono.duration_since(since) >= self.config.topology_timeout);
        if !settled {
            return;
        }
        let gone: Vec<(Slot, Option<Mac>, Option<u64>, &str)> = self
            .nodes
            .values()
            .filter(|node| node.last_heartbeat.is_some() && !node.departed)
            .filter(|node| !self.is_alive(node, now))
            .map(|node| {
                let silent = node.last_heartbeat.map(|last| now.mono.duration_since(last));
                let reason = if self.on_bus(node) { "silent" } else { "off bus" };
                (node.slot, node.mac, silent.map(|silent| silent.as_millis() as u64), reason)
            })
            .collect();
        for (slot, mac, silent_ms, reason) in gone {
            let label = self.slot_label(slot);
            // A heartbeat set `last_heartbeat`, so it named the MAC too.
            let mac = mac.as_ref().map(|mac| tracing::field::display(mac::full(mac)));
            tracing::info!(mac, slot = %label, reason, silent_ms, "node left the fleet");
            if let Some(node) = self.nodes.get_mut(&slot) {
                node.departed = true;
            }
        }
    }

    /// Ask the bridge how it is.
    ///
    /// A bridge with a GPS receiver is also sent the receiver's configuration with every poll, not
    /// just the first. `bulk` drops rather than blocks, so a dropped write has nothing behind it,
    /// and the receiver forgets its configuration whenever the dongle loses power
    /// ([`ubx::valset_rate`] writes RAM only). Rewriting the same values is idempotent, and costs
    /// one 69-byte frame per interval.
    fn poll_bridge(&mut self, now: Now, batch: &mut ActionBatch) {
        self.last_status_poll = Some(now.mono);
        self.write_gps_rate(now, batch);
        batch.bulk.push(HostToBridge::GetStatus);
    }

    /// Queue the receiver's configuration ([`Self::gps_rate`]), if it has one. Within
    /// `aid::WRITE_GAP` of the last write it is pending instead, since the bridge holds one write
    /// at a time (`aid.rs`), and goes at the first tick the gap clears. It turns the receiver's
    /// aiding answers on, which a replay waits for.
    pub(super) fn write_gps_rate(&mut self, now: Now, batch: &mut ActionBatch) {
        let Some(frame) = self.gps_rate() else {
            self.aid.rate_pending = false;
            return;
        };
        self.aid.rate_pending = !self.aid.writer.clear(now.mono);
        if !self.aid.rate_pending && self.aid.writer.send(&frame, now.mono, batch) {
            self.aid.rate_written = true;
        }
    }

    /// Whether the bridge's receiver should send `GSA` and `GSV`: while the view wants them
    /// ([`EngineConfig::gps_sky`]), and while the run waits for a fix, so the log can count the
    /// sky it searches. The runtime reads this after each event to set whether those sentences
    /// build the bridge receiver's sky lists.
    #[must_use]
    pub fn gps_sky(&self) -> bool {
        self.config.gps_sky || self.fix_wait
    }

    /// The fix rate the bridge's receiver is set to, in hertz, as the settings last said. The
    /// runtime reads this after each event to note it on that receiver.
    #[must_use]
    pub const fn gps_rate_hz(&self) -> u8 {
        self.config.gps_rate_hz
    }

    /// The receiver's configuration as it stands, rate and sky, for a connected bridge whose GPS
    /// is in the chain. `None` otherwise.
    fn gps_rate(&self) -> Option<Vec<u8>> {
        if !self.bridge_connected() || self.config.position.bridge_receiver().is_none() {
            return None;
        }
        Some(ubx::valset_rate(self.config.gps_rate_hz, self.gps_sky()))
    }

    /// What carries the nodes, as the bridge last announced it: no carrier before any has.
    #[must_use]
    pub fn node_board(&self) -> NodeBoard {
        snapshot::announced_board(self.bridge.as_ref())
    }

    /// `slot` as the operator reads it on [`Self::node_board`].
    pub(crate) fn slot_label(&self, slot: Slot) -> SlotLabel {
        self.node_board().label(slot)
    }

    /// Whether a bridge is connected now, and so a GPS port: every P4 reads one. `self.bridge`
    /// outlives a disconnect, so the link must be up too. The runtime reads this after each event
    /// for [`PositionChain::stand_down`], so the two never disagree about the bridge.
    #[must_use]
    pub fn bridge_connected(&self) -> bool {
        self.link_up && self.bridge.is_some()
    }

    /// Where the host believes it is: the chain the runtime feeds the bridge's receiver through.
    #[must_use]
    pub const fn position(&self) -> &PositionChain {
        &self.config.position
    }

    /// Where the runtime loads and saves the bridge receiver's database, when aiding is on.
    #[must_use]
    pub const fn gps_aid(&self) -> Option<&AidFiles> {
        self.config.gps_aid.as_ref()
    }

    fn on_message(&mut self, msg: &BridgeToHost, now: Now, batch: &mut ActionBatch) {
        match msg {
            BridgeToHost::FromNode { slot, rx_us, kind, body } => {
                let rx = FromNode { slot: *slot, rx_us: *rx_us, kind: *kind, body };
                // Before `on_from_node`: heartbeats read `reading_live`.
                self.note_arrival(rx.slot, rx.rx_us, now);
                self.on_from_node(&rx, now, batch);
            }
            BridgeToHost::Fleet(report) => self.on_fleet(report, now, batch),
            BridgeToHost::PowerCycled { slot, outcome } => {
                let board = self.node_board();
                let text = power_cycled_text(board, *slot, *outcome);
                tracing::info!(slot = %self.slot_label(*slot), ?outcome, "{text}");
                let id = self.power_answer.map_or(1, |answer| answer.id + 1);
                self.power_answer = Some(PowerAnswer { id, slot: *slot, board, outcome: *outcome });
                self.on_power_cycled(*slot, *outcome, now, batch);
            }
            BridgeToHost::SdFormatted { outcome } => {
                let text = sd_formatted_text(*outcome);
                tracing::info!(?outcome, "{text}");
                let id = self.sd_answer.map_or(1, |answer| answer.id + 1);
                self.sd_answer = Some(SdAnswer { id, outcome: *outcome });
                // The card's new state, now rather than at the next poll.
                batch.bulk.push(HostToBridge::GetStatus);
            }
            BridgeToHost::Status {
                rx_count,
                dropped_tx,
                uptime_ms,
                rx_oversize,
                queues,
                radio_link,
                host_uart_errors,
                fan,
                supply,
                pool,
                planner,
                scan,
                ble,
                present,
                sd,
                bluetooth,
                health,
            } => {
                // Below the baseline means the bridge restarted from zero.
                let baseline = match self.dropped_baseline {
                    Some(baseline) if baseline <= *dropped_tx => baseline,
                    _ => *dropped_tx,
                };
                self.dropped_baseline = Some(baseline);
                self.bridge_status = Some(BridgeStatus {
                    rx_count: *rx_count,
                    dropped_tx: *dropped_tx,
                    dropped_since_attach: dropped_tx - baseline,
                    uptime_ms: *uptime_ms,
                    fan: *fan,
                    sd: *sd,
                    bluetooth: *bluetooth,
                    health: *health,
                });
                batch.records.push(Record::BridgeStatus(BridgeStatusSeen {
                    rx_at_ms: now.unix_ms,
                    rx_count: *rx_count,
                    dropped_tx: *dropped_tx,
                    uptime_ms: *uptime_ms,
                    host_frames: self.counters.frames,
                    rx_oversize: *rx_oversize,
                    queues: queues.clone(),
                    radio_link: *radio_link,
                    host_uart_errors: *host_uart_errors,
                    fan: *fan,
                    supply: *supply,
                    slots_present: *present,
                    // As reported: the engine reads nothing in it, and the view and the store do.
                    bluetooth: *bluetooth,
                    health: *health,
                }));
                // Every heartbeat read so far is no later than this `Status`, so a slot it shows
                // absent holds a node that has not answered since.
                for node in self.nodes.values_mut() {
                    if present & node.slot.bit() == 0 {
                        node.off_bus = true;
                    }
                }
                self.pool = Some(*pool);
                self.planner = Some(*planner);
                self.ble_slot = *ble;
                self.on_scan_mode(*scan, scan::Source::Status, batch);
                // A node off the bus leaves now, not on the next tick.
                self.note_departures(now);
            }
            // Bridge diagnostics are the transport's to log. The engine reads only those that
            // say whether the bridge has a GPS receiver, for the view.
            BridgeToHost::Error { message }
                if matches!(message.as_str(), NO_GPS_RECEIVER | GPS_BUS_REFUSED) =>
            {
                self.bridge_lacks_gps = true;
                self.aid.forget_receiver();
            }
            // A receiver plugged back in starts from its defaults, so it is configured and
            // replayed again.
            BridgeToHost::Log { message } if message.as_str() == GPS_RECEIVER_ANSWERED => {
                self.bridge_lacks_gps = false;
                self.aid.forget_receiver();
            }
            // `Ready` arrives as `LinkEvent::Connected`. An update status answers `update-device`,
            // and a cache status, a send's outcome and the nodes' restart `update-nodes`, which
            // `run` never is. GPS bytes are the runtime's, which feeds them to the position chain
            // before the engine would see them. The SD log's files answer `wartui sd files`,
            // outside a run.
            BridgeToHost::Ready { .. }
            | BridgeToHost::Delivered { .. }
            | BridgeToHost::Undelivered { .. }
            | BridgeToHost::Log { .. }
            | BridgeToHost::Error { .. }
            | BridgeToHost::Gps { .. }
            | BridgeToHost::Update(_)
            | BridgeToHost::CacheImage(_)
            | BridgeToHost::NodesRestarted { .. }
            | BridgeToHost::SdFiles { .. }
            | BridgeToHost::SdData { .. }
            | BridgeToHost::SdRead { .. }
            | BridgeToHost::SdDeleted { .. } => {}
        }
    }

    /// Whether a node has heartbeated recently enough to hold an assignment, and is on the bus.
    #[must_use]
    pub fn is_alive(&self, node: &NodeState, now: Now) -> bool {
        node.last_heartbeat
            .is_some_and(|last| now.mono.duration_since(last) < self.config.topology_timeout)
            && self.on_bus(node)
    }

    /// Whether a node's slot is on the bus, as far as the bridge has said. False from a `Status`
    /// that shows the node's slot absent until the node's next heartbeat
    /// ([`NodeState::off_bus`]). A later `Status` showing the slot present again is not enough: a
    /// rebooting node, or another node pushed into the socket, answers the bus before any
    /// heartbeat says which node is there and what it holds.
    ///
    /// A `Status` is a priority frame and overtakes bulk node frames, so a heartbeat read after it
    /// is almost always newer. A heartbeat queued behind bulk can still arrive after a `Status`
    /// that already shows its slot absent: the node shows as rejoined until the next `Status`.
    #[must_use]
    pub const fn on_bus(&self, node: &NodeState) -> bool {
        !node.off_bus
    }

    /// Whether a node is one the P4 deals a share to, as far as this host can tell: for the view,
    /// which mirrors the P4's membership rule (`wartui_proto::fleet`).
    ///
    /// Alive is not enough. A node that has not said what it is, or whose firmware does not speak
    /// this build's layouts, heartbeats fine but is never dealt a share.
    #[must_use]
    pub fn is_assignable(&self, node: &NodeState, now: Now) -> bool {
        self.is_alive(node, now)
            && node.capabilities.is_some_and(|caps| caps.version.compat_with_host().drivable())
    }

    /// What the bridge last said its planner is asked to scan. `None` before it first says.
    #[must_use]
    pub const fn scan(&self) -> Option<ScanMode> {
        self.scan
    }

    /// Whether this engine drives a capture, and so starts the scan
    /// ([`EngineConfig::auto_start`]) and stops it when the run ends.
    #[must_use]
    pub const fn drives_capture(&self) -> bool {
        self.config.auto_start
    }

    /// Running totals, for tests and for the CLI's non-interactive modes.
    #[must_use]
    pub const fn counters(&self) -> Counters {
        self.counters
    }

    /// The nodes seen so far, ordered by slot.
    pub fn nodes(&self) -> impl Iterator<Item = &NodeState> {
        self.nodes.values()
    }
}
