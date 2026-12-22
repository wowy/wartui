//! The host's side of the P4's fleet planner: the commands that start and stop it, the rule
//! `wartui run` starts it by, and the plan mirrored from its reports.
//!
//! The P4 decides what every node scans (`wartui_proto::fleet`). The host asks it to start, in
//! Wi-Fi or Wi-Fi and Bluetooth, or to stop, and reads back what it is doing: the mode, pool and
//! planner in each `Status`, and every share in each `Fleet` report. Nothing here is believed ahead of
//! the P4 saying so. Each share a report changes becomes an `assignment` row
//! ([`FleetEngine::record_share_changes`]).
//!
//! **A run starts the scan once, on its first connection** ([`Startup`]), in the scan type the run
//! picked at its start ([`EngineConfig::start_bluetooth`](super::EngineConfig::start_bluetooth)),
//! which holds for the run. A P4 found stopped is started in that type. A P4 found scanning, left
//! so by an earlier run that did not quit cleanly, is stopped and then started again in that type,
//! whatever it held, so each capture starts with every node's dedup ring empty. The start waits for
//! the P4 to report stopped, since a start that reached it first would replace the stop and the
//! rings would carry over. Each `Status` that still reports a scan meanwhile sends the stop again,
//! since a stop lost on the link would otherwise leave the run waiting forever. Only an engine told
//! to drive a capture ([`EngineConfig::auto_start`](super::EngineConfig::auto_start)) does any of
//! this: `status`, `sniff`, `pool` and `update-nodes` look at a fleet without starting it.
//!
//! **A run can hold that start for a GPS fix**
//! ([`EngineConfig::wait_for_fix`](super::EngineConfig::wait_for_fix)), so a capture's first
//! rows carry a position. The P4 is still stopped at once; only the start waits
//! ([`Startup::AwaitingFix`]). The gate opens once a receiver has held a fix for [`FIX_WAIT`],
//! timed on the monotonic clock across ticks ([`FleetEngine::check_fix_wait`]), or on the
//! operator's [`Command::StartWithoutFix`]. A held fix means unbroken fix reports, the latest
//! within `gps::FIX_GAP`, rather than the chain's staleness limit: one fix from a receiver that
//! then goes quiet would pass that limit for seconds and place nothing. A gate that opens while
//! the link is down starts the scan on the next `Status` that reports the P4 stopped. The wait
//! happens once: a P4 that resets later is restarted at once.
//!
//! **A wait for the bridge's receiver is logged**, because a slow first fix is otherwise
//! unexplained: nothing in the capture records the sky while no rows flow. The receiver sends its
//! sky sentences for the whole wait (`FleetEngine::gps_sky`), and every [`SEARCH_LOG_EVERY`] the
//! log counts what it sees: satellites in view, tracked, used and strong, and the best signal. Few
//! in view points at the sky view, many weak at the antenna or receiver, and many strong with no
//! fix at a receiver without its almanac. The `fix held` line gives the wait, the bridge's uptime
//! and whether a saved database was written to the receiver first (`aid.rs`), so a run's time to
//! first fix from power-on, aided or not, reads straight off it. The gate's own batch writes the
//! receiver's sky off again, rather than leaving it to the next poll; if another receiver write
//! went within `aid::WRITE_GAP`, the first tick the gap clears sends it.
//!
//! With a platform's location feed in the chain, the bridge's receiver is a bonus most bridges
//! lack, so its sky is logged only while it talks. Otherwise the same cadence logs `awaiting the
//! platform's location` with the feed's loss and the fixes it has taken, which tell a phone whose
//! location is off from one still waiting on its first fix.
//!
//! **After that, the run keeps the scan it wants** (`FleetEngine::wanted`). The P4 boots stopped
//! and keeps no mode, so a P4 that resets mid-run, often under a connection the CH343 holds up,
//! reports stopped, and the run starts it again in the mode it wants. The first `Status` of a
//! reconnect that finds the P4 scanning leaves it alone, and its mode becomes the one the run
//! wants, since another host may have changed it meanwhile. A run whose Bluetooth a host source may
//! take is the exception, below. Any later `Status` naming another scanning mode than the one
//! wanted draws the start again, since that start may have been lost on the link, or a `Status`
//! sent ahead of it may still be arriving. A start in the mode the P4 holds is a no-op on its core,
//! so a stale `Status` costs one duplicate. Only a `Status` drives a resend, of a start or a stop,
//! one per `Status`: a `Fleet` report is pushed on every plan change, and resending on each would
//! multiply the traffic it answers. An operator's
//! [`Command::StopScan`], which a clean quit sends too, clears what the run wants first, so nothing
//! restarts a fleet the operator stopped.
//!
//! **A host source may take the run's Bluetooth** (`docs/sources.md` § "Bluetooth"). Which place
//! has it is the engine's to hold ([`HandOver`]), not one request to the P4, which a dropped link
//! loses. So a reconnect's first `Status` in such a run asks for the scan type the hand-over gives
//! the fleet rather than adopt what the P4 holds: a change of hands sent while the link was down
//! never reached it. The fleet gives Bluetooth up only once the source's `Running` reaches the
//! engine, and asks for Wi-Fi alone at every start, restart and reconnect while the source holds
//! it. It takes it back when the source stops, goes silent or waits [`BLUETOOTH_WAIT_LIMIT`], and
//! a source that gave it back retakes it only after [`BLUETOOTH_RETAKE`] of unbroken running, since
//! each change of hands replans the fleet. A source that has only waited, or was refused, never
//! takes it, so a denied permission never leaves a capture with no Bluetooth.
//!
//! **A watch stops a scan it finds running, once per connection**
//! ([`EngineConfig::stop_found_scan`](super::EngineConfig::stop_found_scan)). A scan no capture
//! takes fills the bridge's queue with sightings; over Bluetooth it is usually a dead host's
//! leftover. The rule applies on every link. Only each connection's first `Status` decides, so a
//! scan started later on that connection runs, and a reconnect to a bridge still scanning, its
//! stop lost, stops it again.

use std::time::{Duration, Instant};

use wartui_proto::bus::Slot;
use wartui_proto::fleet::{Report, ScanMode, Share};
use wartui_proto::link::HostToBridge;

use super::{ActionBatch, Command, FleetEngine, Now};
use crate::feed::FeedView;
use crate::nmea::SkyCounts;
use crate::record::{Record, ShareChange, SourceId};
use crate::source::SourceState;
use crate::ubx;

/// How long a receiver must hold a fix before a run waiting for one starts the scan. Long enough
/// that a receiver's first fix, often a stray one ahead of a steady lock, does not open the gate.
pub const FIX_WAIT: Duration = Duration::from_secs(2);

/// How often a run waiting for a fix logs what the bridge's receiver sees, starting this long into
/// the wait: the sky lists fill only once the receiver has been told to send them.
pub const SEARCH_LOG_EVERY: Duration = Duration::from_secs(30);

/// How long a host source holding the run's Bluetooth may wait, unbroken, before the fleet takes
/// it back: a throttled scanner keeps the job through a short hold, not a long one.
///
/// The design's default, which the issue that builds the first Bluetooth source benches.
pub const BLUETOOTH_WAIT_LIMIT: Duration = Duration::from_secs(60);

/// How long a host source that gave the run's Bluetooth back must run, unbroken, before it takes it
/// again. Each change of hands replans the fleet, so a source that flaps is held down.
///
/// The design's default, which the issue that builds the first Bluetooth source benches.
pub const BLUETOOTH_RETAKE: Duration = Duration::from_secs(60);

/// A run's wait for a GPS fix, held while the gate is shut ([`FleetEngine::check_fix_wait`]).
#[derive(Debug, Default)]
pub(super) struct FixWait {
    /// The first tick of the wait, which the log's wait times count from. `None` before it.
    since: Option<Instant>,
    /// When the wait last logged what the bridge's receiver sees ([`SEARCH_LOG_EVERY`]). `None`
    /// until the first such line.
    searched_at: Option<Instant>,
    /// The receiver's run of fix reports the last tick saw ([`PositionChain::fix_run`]), and the
    /// monotonic instant a tick first saw it. `None` while no receiver holds a fix.
    ///
    /// [`PositionChain::fix_run`]: crate::position::PositionChain::fix_run
    fix_run: Option<(i64, Instant)>,
}

/// Who has the run's Bluetooth: the fleet, or the host source that may take it
/// ([`EngineConfig::bluetooth_source`](super::EngineConfig::bluetooth_source)).
#[derive(Debug)]
pub(super) struct HandOver {
    /// The source.
    pub(super) id: SourceId,
    /// What it last said it is doing.
    state: SourceState,
    /// Since when it has been running, unbroken.
    running_since: Option<Instant>,
    /// Since when it has been waiting, unbroken.
    waiting_since: Option<Instant>,
    /// It has the job, and the fleet scans Wi-Fi alone.
    pub(super) holds: bool,
    /// It has given the job back once, so a retake waits for [`BLUETOOTH_RETAKE`].
    gave_back: bool,
}

impl HandOver {
    pub(super) const fn new(id: SourceId) -> Self {
        Self {
            id,
            state: SourceState::Off,
            running_since: None,
            waiting_since: None,
            holds: false,
            gave_back: false,
        }
    }

    /// Whether the source should hold the job at `now`.
    fn should_hold(&self, now: Instant) -> bool {
        let lasted = |since: Option<Instant>, span: Duration| {
            since.is_some_and(|since| now.saturating_duration_since(since) >= span)
        };
        match self.state {
            SourceState::Running => {
                self.holds || !self.gave_back || lasted(self.running_since, BLUETOOTH_RETAKE)
            }
            SourceState::Waiting => self.holds && !lasted(self.waiting_since, BLUETOOTH_WAIT_LIMIT),
            SourceState::Off
            | SourceState::RadioOff
            | SourceState::Refused
            | SourceState::Absent
            | SourceState::Silent => false,
        }
    }
}

/// What reported a scan mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    /// A `Status`, the answer to the engine's poll.
    Status,
    /// A `Fleet` report, pushed on every plan change.
    Fleet,
}

/// Where a run stands on starting the scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Startup {
    /// Nothing to start: this engine does not drive a capture, or it has started the scan.
    Done,
    /// The run's first `Status` decides. Every start below is in the run's scan type,
    /// [`EngineConfig::start_bluetooth`](super::EngineConfig::start_bluetooth).
    AwaitingStatus,
    /// The P4 was found scanning and asked to stop. Once it reports stopped, the scan starts
    /// again.
    Stopping,
    /// The P4 reported stopped, and the run waits for a GPS fix to start it
    /// ([`FleetEngine::open_fix_gate`]).
    AwaitingFix,
}

impl FleetEngine {
    /// Take an operator's instruction. Each is the bridge's to carry out or hold, so each goes out
    /// at once, most with a `GetStatus` behind it to show the change.
    pub(super) fn on_command(&mut self, command: Command, now: Now, batch: &mut ActionBatch) {
        match command {
            Command::StopScan => {
                // First, so the stopped mode the P4 reports next restarts nothing.
                self.wanted = None;
                // As the stop empties every node's ring.
                self.clear_source_tables();
                self.startup = Startup::Done;
                batch.urgent.push(HostToBridge::StopScan);
                self.end_fix_wait(now, batch);
                batch.bulk.push(HostToBridge::GetStatus);
            }
            Command::StartWithoutFix => {
                if self.fix_wait.is_some() {
                    tracing::info!("operator starts the scan without a GPS fix");
                }
                self.open_fix_gate(now, batch);
            }
            Command::SetExcludedSsids { ssids } => self.config.excluded_ssids = ssids,
            Command::SetGpsRate(rate_hz) => {
                self.config.gps_rate_hz = rate_hz.clamp(*ubx::RATE_HZ.start(), *ubx::RATE_HZ.end());
                self.write_gps_rate(now, batch);
            }
            Command::SetGpsSky(sky) => {
                self.config.gps_sky = sky;
                self.write_gps_rate(now, batch);
            }
            Command::PowerCycle { slot } => batch.bulk.push(HostToBridge::PowerCycle { slot }),
            Command::SetFanDuty { duty } => ask(HostToBridge::SetFan { duty }, batch),
            Command::SetWardriveEsp(on) => ask(HostToBridge::SetWardriveEsp { on }, batch),
            Command::FormatSd => ask(HostToBridge::FormatSd, batch),
            Command::SetSdLog(on) => ask(HostToBridge::SetSdLog { on }, batch),
            Command::SetSdSpeed(speed) => ask(HostToBridge::SetSdSpeed { speed }, batch),
            Command::OpenPairing => ask(HostToBridge::OpenPairing, batch),
            Command::ClearBonds => ask(HostToBridge::ClearBonds, batch),
            Command::SetPool { pool } => ask(HostToBridge::SetPool { pool }, batch),
            Command::SetPlanner(planner) => ask(HostToBridge::SetPlanner { planner }, batch),
        }
    }

    /// While the run waits for a GPS fix, open the gate once a receiver's run of fix reports has
    /// lasted [`FIX_WAIT`]. The chain names the run by its first report's wall-clock stamp, which
    /// serves only as its identity: a new stamp is a new run, and the count starts over. The
    /// duration is measured on `now.mono` from the first tick that saw the run, so an NTP step
    /// on a host with no real-time clock neither stalls nor hurries the gate. The count starts
    /// at that tick rather than at the first report, which costs at most one tick.
    pub(super) fn check_fix_wait(&mut self, now: Now, batch: &mut ActionBatch) {
        let Some(wait) = self.fix_wait.as_mut() else { return };
        let since = *wait.since.get_or_insert(now.mono);
        let held = match self.config.position.fix_run(now.unix_ms) {
            None => {
                wait.fix_run = None;
                false
            }
            Some(run) => {
                let first_seen = match wait.fix_run {
                    Some((seen, first_seen)) if seen == run => first_seen,
                    _ => {
                        wait.fix_run = Some((run, now.mono));
                        now.mono
                    }
                };
                now.mono.duration_since(first_seen) >= FIX_WAIT
            }
        };
        let waited_s = now.mono.duration_since(since).as_secs();
        let bridge_up_s = self.bridge_up_s();
        if held {
            let aided = self.aid.aided;
            tracing::info!(waited_s, bridge_up_s, aided, "gps fix held; the scan may start");
            self.open_fix_gate(now, batch);
        } else {
            self.log_search(since, now, waited_s, bridge_up_s);
        }
    }

    /// Log what the wait is for, at most once per [`SEARCH_LOG_EVERY`] from the wait's start: what
    /// the bridge's receiver sees, while a connected bridge's receiver is in the chain. With a
    /// platform's feed in the chain, that only while the receiver talks, and otherwise the feed's
    /// state.
    fn log_search(&mut self, since: Instant, now: Now, waited_s: u64, bridge_up_s: Option<u64>) {
        let connected = self.bridge_connected();
        let Some(wait) = self.fix_wait.as_mut() else { return };
        let position = &self.config.position;
        let feed = position.feed();
        let bridge = position
            .bridge_receiver()
            .filter(|gps| connected && (feed.is_none() || gps.is_talking(now.unix_ms)));
        if bridge.is_none() && feed.is_none() {
            return;
        }
        let last = wait.searched_at.unwrap_or(since);
        if now.mono.duration_since(last) < SEARCH_LOG_EVERY {
            return;
        }
        wait.searched_at = Some(now.mono);
        if let Some(gps) = bridge {
            let SkyCounts { in_view, tracked, used, best_snr, strong } =
                SkyCounts::of(&gps.view().sky);
            tracing::info!(
                waited_s,
                bridge_up_s,
                in_view,
                tracked,
                used,
                best_snr,
                strong,
                "gps searching"
            );
        } else if let Some(feed) = feed {
            let FeedView { loss, taken, .. } = feed.view();
            tracing::info!(
                waited_s,
                bridge_up_s,
                loss = ?loss,
                taken,
                "awaiting the platform's location"
            );
        }
    }

    /// The bridge's uptime in seconds, as the last `Status` on this connection gave it. `None`
    /// before the first: the last connection's would be a bridge that may since have restarted.
    fn bridge_up_s(&self) -> Option<u64> {
        if !self.link_up || !self.status_seen {
            return None;
        }
        self.bridge_status.map(|status| u64::from(status.uptime_ms / 1000))
    }

    /// Stop waiting for a GPS fix, and start the scan if the P4 has reported stopped and the link
    /// is up. With the link down, the next `Status` reporting stopped starts it.
    pub(super) fn open_fix_gate(&mut self, now: Now, batch: &mut ActionBatch) {
        self.end_fix_wait(now, batch);
        if self.startup == Startup::AwaitingFix && self.link_up {
            self.startup = Startup::Done;
            self.start(self.fleet_bluetooth(), batch);
        }
    }

    /// Stop waiting for a GPS fix and forget the wait's timing. A wait that was running writes the
    /// receiver's sky back to following the view alone, in the batch that ends it.
    fn end_fix_wait(&mut self, now: Now, batch: &mut ActionBatch) {
        if self.fix_wait.take().is_some() {
            self.write_gps_rate(now, batch);
        }
    }

    /// Start the run's first scan in the run's scan type, or hold it for a GPS fix
    /// ([`Startup::AwaitingFix`]).
    fn start_or_await_fix(&mut self, batch: &mut ActionBatch) {
        if self.fix_wait.is_some() {
            tracing::info!("device stopped; waiting for a GPS fix to start the scan");
            self.startup = Startup::AwaitingFix;
        } else {
            self.startup = Startup::Done;
            self.start(self.fleet_bluetooth(), batch);
        }
    }

    /// Whether the fleet scans the run's Bluetooth: the run was started with it, and no host source
    /// holds it.
    pub(super) fn fleet_bluetooth(&self) -> bool {
        self.config.start_bluetooth && !self.source_has_bluetooth()
    }

    /// Whether a host source holds the run's Bluetooth.
    pub(super) fn source_has_bluetooth(&self) -> bool {
        self.hand_over.as_ref().is_some_and(|hand| hand.holds)
    }

    /// The Bluetooth source's new state: note when its running or waiting began, then settle who
    /// holds the job.
    pub(super) fn on_bluetooth_source_state(
        &mut self,
        id: SourceId,
        state: SourceState,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let Some(hand) = self.hand_over.as_mut().filter(|hand| hand.id == id) else { return };
        if hand.state != state {
            hand.running_since = (state == SourceState::Running).then_some(now.mono);
            hand.waiting_since = (state == SourceState::Waiting).then_some(now.mono);
            hand.state = state;
        }
        self.settle_bluetooth(now, batch);
    }

    /// Give the run's Bluetooth to whoever should hold it at `now`, on a state and on each tick,
    /// which times a wait and a retake. A change of hands while the run wants a scan asks the P4
    /// for the scan type that follows.
    pub(super) fn settle_bluetooth(&mut self, now: Now, batch: &mut ActionBatch) {
        let Some(hand) = self.hand_over.as_mut() else { return };
        let holds = hand.should_hold(now.mono);
        if holds == hand.holds {
            return;
        }
        hand.holds = holds;
        hand.gave_back |= !holds;
        let (id, state) = (hand.id.0, hand.state);
        if holds {
            tracing::info!(id, "a host source takes the run's Bluetooth from the fleet");
        } else {
            tracing::info!(id, ?state, "the fleet takes the run's Bluetooth back");
        }
        if self.wanted.is_some() {
            self.start(self.fleet_bluetooth(), batch);
        }
    }

    /// Ask the P4 to scan, and remember it as the scan this run wants.
    fn start(&mut self, bluetooth: bool, batch: &mut ActionBatch) {
        self.wanted = Some(bluetooth);
        batch.urgent.push(HostToBridge::StartScan { bluetooth });
        batch.bulk.push(HostToBridge::GetStatus);
    }

    /// The P4 reported `mode` in a `source`: take it, and move the run's start on.
    pub(super) fn on_scan_mode(&mut self, mode: ScanMode, source: Source, batch: &mut ActionBatch) {
        self.scan = Some(mode);
        let from_status = source == Source::Status;
        let first_status = from_status && !std::mem::replace(&mut self.status_seen, true);
        match (self.startup, mode) {
            (Startup::Done, ScanMode::Stopped) => {
                // The P4 reset, and boots stopped. A `Status` queued just ahead of the run's own
                // start also says stopped, and costs one duplicate start, which the P4's core
                // takes as a no-op.
                if let Some(wanted) = self.wanted {
                    let bluetooth = wanted && !self.source_has_bluetooth();
                    tracing::info!(bluetooth, "device found stopped; restarting the scan");
                    self.start(bluetooth, batch);
                }
            }
            (Startup::Done, ScanMode::Wifi | ScanMode::WifiBluetooth) => {
                let bluetooth = mode == ScanMode::WifiBluetooth;
                if self.config.stop_found_scan && first_status && self.wanted.is_none() {
                    tracing::info!(?mode, "device found scanning with no capture; stopping it");
                    stop(batch);
                }
                match self.wanted {
                    // With a host source that may take the run's Bluetooth, the engine holds who
                    // has it, and a reconnect asks for that rather than adopt the P4's mode.
                    Some(_) if first_status && self.hand_over.is_some() => {
                        let wanted = self.fleet_bluetooth();
                        if wanted == bluetooth {
                            self.wanted = Some(wanted);
                        } else {
                            tracing::info!(
                                ?mode,
                                wanted,
                                "device scanning another mode than the Bluetooth hand-over gives it; asking for that"
                            );
                            self.start(wanted, batch);
                        }
                    }
                    // A reconnect adopts what the P4 is doing.
                    Some(_) if first_status => self.wanted = Some(bluetooth),
                    Some(wanted) if from_status && wanted != bluetooth => {
                        tracing::info!(?mode, wanted, "device scanning another mode; asking again");
                        batch.urgent.push(HostToBridge::StartScan { bluetooth: wanted });
                    }
                    _ => {}
                }
            }
            (Startup::AwaitingStatus, ScanMode::Stopped) => self.start_or_await_fix(batch),
            (Startup::AwaitingStatus, ScanMode::Wifi | ScanMode::WifiBluetooth) => {
                tracing::info!(?mode, "device found scanning; stopping it to start this capture");
                self.startup = Startup::Stopping;
                stop(batch);
            }
            (Startup::Stopping, ScanMode::Stopped) => self.start_or_await_fix(batch),
            // The stop may have been lost on the link. The next poll's `Status` says whether it
            // landed, so no `GetStatus` goes with it.
            (Startup::Stopping, ScanMode::Wifi | ScanMode::WifiBluetooth) if from_status => {
                batch.urgent.push(HostToBridge::StopScan);
            }
            (Startup::Stopping, ScanMode::Wifi | ScanMode::WifiBluetooth) => {}
            // The gate opened while the link was down. Like the first start, this one waits for a
            // `Status`.
            (Startup::AwaitingFix, ScanMode::Stopped) if from_status => {
                if self.fix_wait.is_none() {
                    self.startup = Startup::Done;
                    self.start(self.fleet_bluetooth(), batch);
                }
            }
            (Startup::AwaitingFix, ScanMode::Stopped) => {}
            // Something started the P4 during the wait: the same rule as a P4 found scanning.
            (Startup::AwaitingFix, ScanMode::Wifi | ScanMode::WifiBluetooth) => {
                tracing::info!(?mode, "device scanning while waiting for a GPS fix; stopping it");
                self.startup = Startup::Stopping;
                stop(batch);
            }
        }
    }

    /// A new connection. The mirror is the last P4's, so it goes. A stop sent before the link
    /// dropped may have been lost, so it goes again.
    pub(super) fn on_connected_scan(&mut self, batch: &mut ActionBatch) {
        self.fleet = None;
        self.status_seen = false;
        if self.startup == Startup::Stopping {
            stop(batch);
        }
    }

    /// The P4's plan, from a `Fleet` report. Its mode completes a stop, but the run's first
    /// decision waits for a `Status`, the answer to the engine's own poll.
    pub(super) fn on_fleet(&mut self, report: &Report, now: Now, batch: &mut ActionBatch) {
        self.record_share_changes(report, now, batch);
        self.fleet = Some(report.clone());
        if self.startup == Startup::AwaitingStatus {
            self.scan = Some(report.mode);
        } else {
            self.on_scan_mode(report.mode, Source::Fleet, batch);
        }
    }

    /// Record each slot whose share `report` changes: a share listed that differs from the one
    /// last recorded for its slot, and a slot last recorded with a share that `report` leaves out,
    /// as withdrawn. The comparison is against the last report of any connection, so the first
    /// report after a reconnect records only what differs from the last one before it.
    fn record_share_changes(&mut self, report: &Report, now: Now, batch: &mut ActionBatch) {
        for share in &report.shares {
            if self.recorded_shares.get(&share.slot) != Some(share) {
                self.recorded_shares.insert(share.slot, *share);
                batch.records.push(Record::Share(ShareChange {
                    rx_at_ms: now.unix_ms,
                    slot: share.slot,
                    epoch: share.epoch,
                    channels: share.channels,
                    ble: share.ble,
                }));
            }
        }
        let withdrawn: Vec<Slot> = self
            .recorded_shares
            .keys()
            .filter(|slot| !report.shares.iter().any(|share| share.slot == **slot))
            .copied()
            .collect();
        for slot in withdrawn {
            self.recorded_shares.remove(&slot);
            batch.records.push(Record::Share(ShareChange::withdrawn(now.unix_ms, slot)));
        }
    }

    /// The share the P4's last report gives the node in `slot`, if any.
    pub(super) fn share_at(&self, slot: Slot) -> Option<Share> {
        self.fleet.as_ref()?.shares.iter().find(|share| share.slot == slot).copied()
    }
}

/// Send `request`, then ask for the `Status` that shows what it changed.
fn ask(request: HostToBridge, batch: &mut ActionBatch) {
    batch.bulk.push(request);
    batch.bulk.push(HostToBridge::GetStatus);
}

/// Ask the P4 to stop, then for the `Status` that shows it.
fn stop(batch: &mut ActionBatch) {
    batch.urgent.push(HostToBridge::StopScan);
    batch.bulk.push(HostToBridge::GetStatus);
}
