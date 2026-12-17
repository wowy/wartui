//! Wiring: link in, engine in the middle, store and UI out.
//!
//! The only place that reads a clock and decides *when* things happen.
//! [`crate::engine::FleetEngine`] decides what happens. It reads tokio's clock, so a paused test
//! drives the engine and the simulator on one clock, as `FleetEngine::note_arrival` needs to
//! compare bridge-elapsed with host-elapsed time.
//!
//! **One loop serves a capture ([`drive`]) and a watch ([`watch`]).** A watch shows a bridge and
//! its nodes before any capture exists, and a watch that drifted from `drive` would show a fleet
//! the capture then contradicts. The two differ only in the store: a watch has none, so it writes
//! no row and keeps no settings log, and its snapshots count nothing written.
//!
//! **The bridge's GPS bytes stop here.** They go to the bridge's receiver in the position chain
//! ([`crate::gps::Gps::feed_bytes`]) and never reach the engine, which reads positions through the
//! chain like any other. Only the receiver's aiding replies, its database frames and its answers to
//! aiding, go on, as [`AidEvent::Heard`]. The host's puck search stands down for the connected
//! bridge's receiver by its tier's rule, while that one sends sentences or while it holds a fix
//! ([`crate::PositionChain::stand_down`], applied after each of the bridge's GPS messages, each
//! tick, connect and disconnect); it resumes when the rule lets go or the bridge disconnects.
//! Whether a bridge is connected is the engine's to say ([`FleetEngine::bridge_connected`]), read
//! after the engine has seen each link event. Each connection, and each disconnect, starts the
//! bridge's stream over. Whether the bridge receiver's `GSA` and `GSV` build its sky lists
//! ([`crate::gps::Gps::set_sky_lists`]) follows [`FleetEngine::gps_sky`], read after the engine has
//! seen each event, so the lists stop in the same batch that tells the receiver to stop sending
//! them, and one in flight leaves no satellites behind. The rate the engine sets that receiver to
//! ([`FleetEngine::gps_rate_hz`]) is noted on it the same way ([`crate::gps::Gps::note_written`]),
//! for the view's word on a receiver that falls short.
//!
//! **The receiver's saved database is read and written here** ([`FleetEngine::gps_aid`]). Each
//! connect loads the bridge's file by its address and hands it to the engine
//! ([`AidEvent::Loaded`]) before the next event. A save runs on a blocking thread, one at a time,
//! so two never share the temporary file; on the way out, after a stop, it is waited for, since a
//! run that ends at the ignition has no later chance.
//!
//! **A host source's feed is drained here** ([`SightingFeed`]), on each tick, into an
//! [`Event::Source`] for its sightings and an [`Event::SourceState`] for a change of state. The
//! engine places and records them; a feed never reaches the store. A source that has reported
//! nothing for [`SILENT_AFTER`], on tokio's clock, reaches the engine as
//! [`SourceState::Silent`], once until it reports again. Each feed's scanning flag follows
//! [`FleetEngine::source_scanning`], read after every event, so a source starts and stops with
//! the run.
//!
//! **A capture ends by stopping the scan.** When `stop` fires, [`drive`] tells the engine to stop
//! the P4's scan and turns every source off, and keeps reading until the P4 reports stopped or
//! [`QUIT_WAIT`] passes. Dropping the link at once could lose the frame, and the fleet would scan
//! on into the next run, which stops it again at its start.
//!
//! **A capture that ends itself takes that same path.** The engine asks for it when the disk is
//! nearly full ([`crate::engine::ActionBatch::stop`]), and [`quit`] answers that and `stop` alike,
//! so the P4 and the sources stop, the last batch commits and the capture is closed out either
//! way. The reason is the engine's to keep: a run told to stop first has none, and one already
//! ending itself keeps its own whatever arrives after.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use wartui_bridge::pace::{self, PacedSender};
use wartui_bridge::{BridgeInfo, LinkEvent, LinkHandle};
use wartui_proto::bus::{DownMsg, UpType, UpdateStatus};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{BridgeToHost, HostToBridge, Undelivered};
use wartui_proto::mac;
use wartui_proto::radio_link::update::{self, Op, Sender, Stage};

use crate::aid::{AidFiles, SavedAid};
use crate::engine::{
    AidAction, AidEvent, Command, Event, FleetEngine, HostSample, Now, Snapshot, StopReason,
    StorePeaks, StoreStats,
};
use crate::health::{Health, HealthReader};
use crate::ota::{Failure, OtaEvent, OtaImage, OtaSession, Outcome, Progress};
use crate::record::{CaptureSettings, Record, SourceId};
use crate::source::{SILENT_AFTER, SightingFeed, SourceState};
use crate::space::FreeSpace;
use crate::store::{Store, StoreReport};
use crate::ubx;

/// How often the engine ages liveness and republishes the snapshot.
///
/// Four times a second: fast enough that a node going quiet is noticed while the
/// operator is still looking, slow enough not to redraw per observation.
pub const TICK: Duration = Duration::from_millis(250);

/// How often the host records its own state as a `host_status` row.
///
/// Five seconds, the bridge's status poll (`EngineConfig::status_interval`), so both timelines
/// share a resolution. On its own timer rather than the poll's replies, so the host keeps recording
/// while the bridge is gone, when a sagging supply matters most.
pub const HOST_SAMPLE: Duration = Duration::from_secs(5);

/// The current time, in both forms the engine needs.
#[must_use]
pub fn now() -> Now {
    Now {
        mono: tokio::time::Instant::now().into_std(),
        unix_ms: jiff::Timestamp::now().as_millisecond(),
    }
}

/// The longest a capture waits, once told to stop, for the P4 to report its scan stopped.
pub const QUIT_WAIT: Duration = Duration::from_millis(1_500);

/// How many operator instructions may be waiting at once.
///
/// Small on purpose: a queue deeper than the operator's patience would replay a burst
/// of settings minutes after they stopped pressing the key.
pub const COMMAND_QUEUE: usize = 8;

/// How a capture ended, from [`drive`].
#[derive(Debug, Clone, Default)]
pub struct Ended {
    /// What the store's writer did.
    pub report: StoreReport,
    /// Why the capture ended itself, or `None` when it was stopped or its link closed.
    pub reason: Option<StopReason>,
}

/// Run the fleet until the link closes, `stop` fires or the disk runs short, writing the capture to
/// `store`. A capture's engine then stops the scan first ([`QUIT_WAIT`]).
///
/// Consumes the store so the last batch commits and `ended_at` is written before returning: an
/// interrupted capture is still a complete database. Returns what the store's writer did, and why
/// the capture ended itself if it did. Borrows the link, which stays open after a stop, so the
/// caller can go on to update over it or start another capture.
///
/// `announced` is the bridge the link announced before this capture began, when the caller took
/// its `Connected` already: a link a previous capture gave back, or one a front end waited on for
/// the bridge's `Ready`. The transport sends `Connected` again only on a new life, so the capture
/// takes it as its first event, through the same path as one off the link. `None` is a link not
/// yet read from, or one whose last `Ready` went unread ([`LinkHandle::reached`] with no
/// [`LinkHandle::announced`]): that capture starts on the `Incompatible` the link already read.
///
/// `health` is called once per host sample ([`HOST_SAMPLE`]) for the host's own health. `None`
/// records [`Health::default`], every value unread. `space` is read beside it, for the free space
/// that ends the capture ([`crate::space`]). `None` leaves only a write that finds the disk full.
///
/// `sources` are the receivers on the host the capture takes sightings from beside the fleet, each
/// named in the engine's [`EngineConfig::sources`](crate::engine::EngineConfig::sources).
// Each is a separate end the capture is wired to; a struct to hold them would only rename them.
#[allow(clippy::too_many_arguments)]
pub async fn drive(
    link: &mut LinkHandle,
    announced: Option<BridgeInfo>,
    store: Store,
    engine: FleetEngine,
    snapshot: watch::Sender<Arc<Snapshot>>,
    commands: mpsc::Receiver<Command>,
    stop: oneshot::Receiver<()>,
    health: Option<HealthReader>,
    space: Option<Box<dyn FreeSpace>>,
    sources: Vec<SightingFeed>,
) -> Ended {
    let reason = run(
        link,
        announced,
        Some(&store),
        engine,
        snapshot,
        commands,
        stop,
        health,
        space,
        sources,
    )
    .await;
    Ended { report: store.close_for(reason), reason }
}

/// Run the fleet as [`drive`] does, with no store: the engine's records are dropped and its
/// settings go unlogged. Its counters still count what arrived, and the host's health still
/// reaches the snapshot.
///
/// An engine that drives no capture ([`FleetEngine::drives_capture`]) leaves the scan as it found
/// it when `stop` fires. The link stays open, as [`drive`] leaves it.
pub async fn watch(
    link: &mut LinkHandle,
    announced: Option<BridgeInfo>,
    engine: FleetEngine,
    snapshot: watch::Sender<Arc<Snapshot>>,
    commands: mpsc::Receiver<Command>,
    stop: oneshot::Receiver<()>,
    health: Option<HealthReader>,
) {
    run(link, announced, None, engine, snapshot, commands, stop, health, None, Vec::new()).await;
}

/// One source's feed, with what the runtime last handed the engine of it.
struct Feed {
    feed: SightingFeed,
    id: SourceId,
    /// The state last handed on. `None` before the first drain, so the first hands its state on.
    state: Option<SourceState>,
    /// The feed's report count at the last drain.
    reports: u64,
    /// When the report count last moved, or the run began.
    heard: tokio::time::Instant,
    /// The feed's running drop and refusal totals last handed on.
    dropped: u64,
    refused: u64,
}

impl Feed {
    fn new(feed: SightingFeed) -> Self {
        Self {
            id: feed.id(),
            feed,
            state: None,
            reports: 0,
            heard: tokio::time::Instant::now(),
            dropped: 0,
            refused: 0,
        }
    }

    /// Drain the feed into `queued`: its sightings, or changed totals, then a change of state. A
    /// source whose reports have not moved for [`SILENT_AFTER`] is [`SourceState::Silent`].
    fn drain(&mut self, now: tokio::time::Instant, queued: &mut VecDeque<Event>) {
        let drained = self.feed.drain();
        if drained.reports != self.reports {
            self.reports = drained.reports;
            self.heard = now;
        }
        let state = if now.duration_since(self.heard) >= SILENT_AFTER {
            SourceState::Silent
        } else {
            drained.state
        };
        if !drained.sightings.is_empty()
            || drained.dropped != self.dropped
            || drained.refused != self.refused
        {
            self.dropped = drained.dropped;
            self.refused = drained.refused;
            queued.push_back(Event::Source {
                id: self.id,
                sightings: drained.sightings,
                dropped: drained.dropped,
                refused: drained.refused,
            });
        }
        if self.state != Some(state) {
            if state == SourceState::Silent {
                tracing::warn!(
                    id = self.id.0,
                    "a source has reported nothing; taking it as stopped"
                );
            }
            self.state = Some(state);
            queued.push_back(Event::SourceState { id: self.id, state });
        }
    }
}

/// Set each source's scanning flag from the engine, or turn every one off.
fn steer(feeds: &[Feed], engine: Option<&FleetEngine>) {
    for feed in feeds {
        feed.feed.set_scanning(engine.is_some_and(|engine| engine.source_scanning(feed.id)));
    }
}

/// The store's running totals, or none without one.
fn stats(store: Option<&Store>) -> StoreStats {
    store.map_or_else(StoreStats::default, Store::stats)
}

/// End the run, for `stop` and for the engine's own request alike. Turns every source off, and
/// returns the event that stops the P4's scan, having set `quitting` to when the wait for its answer
/// ends, or `None` to end at once: a watch leaves the scan alone, and with no bridge connected there
/// is nobody to tell.
fn quit(
    engine: &mut FleetEngine,
    feeds: &[Feed],
    quitting: &mut Option<tokio::time::Instant>,
) -> Option<Event> {
    engine.end();
    steer(feeds, None);
    if !(engine.drives_capture() && engine.bridge_connected()) {
        return None;
    }
    *quitting = Some(tokio::time::Instant::now() + QUIT_WAIT);
    Some(Event::Command(Command::StopScan))
}

/// The loop [`drive`] and [`watch`] share. Writes to `store` when there is one, and leaves it open.
/// Returns why the run ended itself, if it did.
#[allow(clippy::too_many_arguments)]
async fn run(
    link: &mut LinkHandle,
    announced: Option<BridgeInfo>,
    store: Option<&Store>,
    mut engine: FleetEngine,
    snapshot: watch::Sender<Arc<Snapshot>>,
    mut commands: mpsc::Receiver<Command>,
    mut stop: oneshot::Receiver<()>,
    mut health: Option<HealthReader>,
    mut space: Option<Box<dyn FreeSpace>>,
    sources: Vec<SightingFeed>,
) -> Option<StopReason> {
    let mut feeds: Vec<Feed> = sources.into_iter().map(Feed::new).collect();
    let mut settings = SettingsLog::default();
    if let Some(store) = store {
        settings.record(store, engine.capture_settings(), now());
    }
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut host_ticker = tokio::time::interval(HOST_SAMPLE);
    host_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The first tick is immediate, so a capture opens on a host row that `analyze` reads
    // the rest against, and its figures cover the capture from the start.
    let mut sample = |store: Option<&Store>| HostSample {
        store: stats(store),
        peaks: store.map_or_else(StorePeaks::default, Store::take_peaks),
        health: health.as_mut().map_or_else(Health::default, |read| read()),
        free_bytes: space.as_mut().and_then(|space| space.free_bytes()),
    };
    // Once the UI is gone this branch is disabled. A closed receiver is always ready, and would
    // spin the loop for the rest of the capture.
    let mut steerable = true;
    let bridge_gps = engine.position().bridge_receiver().cloned();
    let aid_files = engine.gps_aid().cloned();
    // The save in flight, so the next waits for it.
    let mut saving: Option<tokio::task::JoinHandle<()>> = None;
    // What the bridge receiver's sky lists were last set to: off, as `Gps::bridged` starts them.
    let mut sky_lists = false;
    // The rate the bridge's receiver was last noted as set to, so a change is noted once.
    let mut rate_noted: Option<u8> = None;
    // Once a capture is ending: when to give up waiting for the P4 to stop.
    let mut quitting: Option<tokio::time::Instant> = None;
    // The engine asked for the end, answered once its batch is done and `queued` is empty.
    let mut asked = false;
    // Events to handle before the next read: the announcement the capture starts on, a loaded
    // database, the receiver's aiding replies, or what a tick drained from the sources.
    let mut queued: VecDeque<Event> = announced
        .map(|info| Event::Link(LinkEvent::Connected(info)))
        .or_else(|| {
            let core =
                link.reached().filter(|core| !core.compatible() && link.announced().is_none());
            core.map(|&core| Event::Link(LinkEvent::Incompatible { core, fresh: false }))
        })
        .into_iter()
        .collect();

    loop {
        let event = if let Some(event) = queued.pop_front() {
            event
        } else if std::mem::take(&mut asked) && quitting.is_none() {
            match quit(&mut engine, &feeds, &mut quitting) {
                Some(event) => event,
                None => break,
            }
        } else {
            tokio::select! {
                biased;
                _ = &mut stop, if quitting.is_none() => match quit(&mut engine, &feeds, &mut quitting) {
                    Some(event) => event,
                    None => break,
                },
                () = tokio::time::sleep_until(quitting.unwrap_or_else(tokio::time::Instant::now)),
                    if quitting.is_some() =>
                {
                    tracing::warn!("the device did not report its scan stopped; quitting anyway");
                    break;
                }
                // Ahead of the ticker, so pressing a key does not wait out a tick
                // and then miss the heartbeat it was meant to catch.
                command = commands.recv(), if steerable => match command {
                    Some(command) => Event::Command(command),
                    // The UI has gone. The capture carries on to the end, unsteered.
                    None => {
                        steerable = false;
                        continue;
                    }
                },
                _ = ticker.tick() => Event::Tick,
                _ = host_ticker.tick() => Event::HostSample(sample(store)),
                event = link.recv() => match event {
                    Some(event) => Event::Link(event),
                    // The transport gave up. A cable falling out is different: it surfaces as
                    // `Disconnected` and reconnects.
                    None => break,
                },
            }
        };

        match &event {
            // The engine ignores these, so what it last said about the bridge still holds.
            Event::Link(LinkEvent::Message(BridgeToHost::Gps { bytes })) => {
                let now_ms = jiff::Timestamp::now().as_millisecond();
                if let Some(gps) = &bridge_gps {
                    let replies = gps.feed_bytes(bytes, now_ms);
                    if !replies.is_empty() && aid_files.is_some() {
                        queued.push_back(Event::GpsAid(AidEvent::Heard(replies)));
                    }
                }
                engine.position().stand_down(now_ms, engine.bridge_connected());
                continue;
            }
            Event::Link(
                LinkEvent::Connected(_)
                | LinkEvent::Incompatible { .. }
                | LinkEvent::Disconnected { .. },
            ) => {
                if let Some(gps) = &bridge_gps {
                    gps.reset_stream();
                }
            }
            // A quiet receiver sends nothing to age its fix by, nor to resume the host's search.
            // The sources' drains follow the tick.
            Event::Tick => {
                if let Some(gps) = &bridge_gps {
                    gps.tick(jiff::Timestamp::now().as_millisecond());
                }
                let at = tokio::time::Instant::now();
                for feed in &mut feeds {
                    feed.drain(at, &mut queued);
                }
            }
            _ => {}
        }
        // The events that re-decide the stand-down, once the engine has seen them, so a connect or
        // disconnect counts.
        let restands = matches!(
            event,
            Event::Tick
                | Event::Link(
                    LinkEvent::Connected(_)
                        | LinkEvent::Incompatible { .. }
                        | LinkEvent::Disconnected { .. }
                )
        );

        let publish = matches!(
            event,
            Event::Tick
                | Event::Command(_)
                | Event::Link(
                    LinkEvent::Connected(_)
                        | LinkEvent::Incompatible { .. }
                        | LinkEvent::Disconnected { .. }
                )
        );

        // The P4's answer to the stop: a report of its mode, read after the stop was sent.
        let reports_mode = matches!(
            event,
            Event::Link(LinkEvent::Message(BridgeToHost::Status { .. } | BridgeToHost::Fleet(_)))
        );

        let connected_to = match &event {
            Event::Link(LinkEvent::Connected(info)) => Some(info.mac),
            _ => None,
        };

        let now = now();
        let batch = engine.handle(event, now);
        asked |= batch.stop.is_some();
        // After a quit the sources stay off, whatever the engine still wants until the P4 stops.
        if quitting.is_none() {
            steer(&feeds, Some(&engine));
        }
        if let Some(store) = store {
            settings.record(store, engine.capture_settings(), now);
        }
        if engine.gps_sky() != sky_lists {
            sky_lists = engine.gps_sky();
            if let Some(gps) = &bridge_gps {
                gps.set_sky_lists(sky_lists);
            }
        }
        let rate = ubx::clamp_rate(engine.gps_rate_hz());
        if rate_noted != Some(rate) {
            rate_noted = Some(rate);
            if let Some(gps) = &bridge_gps {
                gps.note_written(rate);
            }
        }
        if restands {
            let now_ms = jiff::Timestamp::now().as_millisecond();
            engine.position().stand_down(now_ms, engine.bridge_connected());
        }

        // Without a store the records go nowhere.
        if let Some(store) = store.filter(|_| !batch.records.is_empty()) {
            store.submit(batch.records);
        }
        for cmd in batch.urgent {
            if let Err(e) = link.send_urgent(cmd) {
                tracing::warn!("dropping an urgent command: {e}");
            }
        }
        for cmd in batch.bulk {
            if let Err(e) = link.send_bulk(cmd) {
                tracing::debug!("dropping a bulk command: {e}");
            }
        }
        if let Some(files) = &aid_files {
            // Read inline, unlike the save: once per connect, about 64 KiB at most and
            // 4–15 KB measured, too little to stall the loop.
            if let Some(mac) = connected_to.filter(|_| engine.bridge_connected()) {
                queued.push_back(Event::GpsAid(AidEvent::Loaded(files.load(&mac))));
            }
            if let Some(AidAction::Save { mac, file }) = batch.gps_aid {
                if let Some(previous) = saving.take() {
                    let _ = previous.await;
                }
                let files = files.clone();
                let task = tokio::task::spawn_blocking(move || save_aid(&files, &mac, &file));
                if quitting.is_some() {
                    let _ = task.await;
                } else {
                    saving = Some(task);
                }
            }
        }

        if publish {
            let view = Arc::new(engine.snapshot(now, stats(store)));
            // Lossy on purpose: the UI wants the latest state, and one that stopped reading must
            // not slow the engine.
            let _ = snapshot.send(view);
        }
        if quitting.is_some() && reports_mode && engine.scan() == Some(ScanMode::Stopped) {
            break;
        }
    }

    steer(&feeds, None);
    if let Some(task) = saving {
        let _ = task.await;
    }
    // Whatever ended the loop, the last sample below is no reason for it.
    engine.end();
    let now = now();
    if let Some(store) = store {
        // Before the last host row, so its drop count includes a lost settings change.
        settings.finish(store);
        // So a capture always ends on a host row holding its final counts.
        store.submit(engine.handle(Event::HostSample(sample(Some(store))), now).records);
    }
    // With or without a store: the owner reads the bridge from the last snapshot.
    let _ = snapshot.send(Arc::new(engine.snapshot(now, stats(store))));
    engine.stopping()
}

/// Save the bridge receiver's database, saying how it went.
fn save_aid(files: &AidFiles, mac: &wartui_proto::mac::Mac, file: &SavedAid) {
    let path = files.path(mac);
    match files.save(mac, file) {
        Ok(()) => tracing::debug!(path = %path.display(), "gps aiding saved"),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "could not save the gps aiding");
        }
    }
}

/// Ask the P4 to stop its scan and wait up to `wait` for it to report stopped, returning whether
/// it did. `wartui update-nodes` calls it before its first update record, so no node is sweeping
/// while it takes an image. What arrives meanwhile is read and dropped.
pub async fn stop_scan(link: &mut LinkHandle, wait: Duration) -> bool {
    if link.send_urgent(HostToBridge::StopScan).is_err()
        || link.send_bulk(HostToBridge::GetStatus).is_err()
    {
        return false;
    }
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let event = match tokio::time::timeout_at(deadline, link.recv()).await {
            Ok(Some(event)) => event,
            Ok(None) | Err(_) => return false,
        };
        match event {
            LinkEvent::Message(BridgeToHost::Status { scan: ScanMode::Stopped, .. }) => {
                return true;
            }
            LinkEvent::Message(BridgeToHost::Fleet(report)) if report.mode == ScanMode::Stopped => {
                return true;
            }
            _ => {}
        }
    }
}

/// How often [`drive_fleet`] ticks its sessions: well inside their 500 ms status timeout.
pub const OTA_TICK: Duration = Duration::from_millis(50);

/// What [`drive_fleet`] reports as it goes, for showing.
#[derive(Debug, Clone, Copy)]
pub enum FleetReport<'a> {
    /// The P4 checked the image uploaded into its cache, this long after the drive started.
    Cached(Duration),
    /// Session `index` stands at `progress`.
    Session(usize, &'a Progress),
}

/// Why [`drive_fleet`] ended a fleet before its sessions did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetError {
    /// The P4 refused or lost the upload into its cache.
    Upload(update::Failure),
    /// The P4 answered a chunk `NoImage` after checking the image: it lost the image since.
    CacheLost,
}

/// Run every node's update at once to its end, or until `stop` resolves, which cancels them all.
/// Returns each session's outcome, in the order given.
///
/// `image`, when given, is uploaded into the P4's node image cache beside the sessions' `begin`s,
/// and the sessions are told once the P4 has checked it ([`OtaEvent::Cached`]); none sends a
/// chunk before. Without one, nothing is uploaded and no session is told, so pass it whenever a
/// session streams. The upload is paced to the link (`wartui_bridge::pace`), and polled again as
/// soon as the link has written its last op; the sessions' records go out as they are due. An
/// upload the P4 refuses or loses cancels every session, which sends each its
/// abort, and is the error. So is the first chunk answered `NoImage` once the image is checked
/// ([`Failure::CacheLost`]), since every session's next chunk meets the same answer. The sessions
/// keep their outcomes then. A `Begin` for the image the cache already holds is answered
/// `Verified` at once, and the upload ends there. An upload left unverified, by `stop`, by its
/// failure or by every session ending first, is ended with an `Abort` once the sessions have ended
/// (`pace::abort`), since the P4 holds its cache session open and its SD log paused until then.
/// One the link stopped writing is not: the `Abort` would wait behind the same stall. A verified
/// image is never aborted: the nodes are fed from it.
///
/// Every event goes to every session still running, and each reads only its own: its node's
/// records, and the delivery answers to its own ids, which no two sessions share
/// ([`crate::ota::Ids`]). A session that fails leaves the rest running. A cancel still sends each
/// session's abort. `report` is called for every session after every event, and once when the
/// cache holds the image, for showing.
///
/// Every record sent, every delivery answer, every status from a node, every phase change and the
/// upload's end are logged at debug level with structured fields, so a bench log of an update
/// can be read back by a script.
///
/// # Errors
/// Why the P4 refused or lost the upload, or lost the image after checking it.
pub async fn drive_fleet(
    link: &mut LinkHandle,
    sessions: &mut [OtaSession],
    image: Option<&OtaImage>,
    stop: impl std::future::Future<Output = ()>,
    mut report: impl FnMut(FleetReport<'_>),
) -> Result<Vec<Outcome>, FleetError> {
    tokio::pin!(stop);
    let started = tokio::time::Instant::now();
    let mut cache =
        image.map(|image| PacedSender::new(Sender::new(&image.bytes, image.sha256, &image.sha256)));
    let mut written = link.written();
    let mut failed = None;
    let mut ticker = tokio::time::interval(OTA_TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut phases: Vec<_> = sessions.iter().map(|session| session.progress().phase).collect();
    for (session, phase) in sessions.iter().zip(&phases) {
        tracing::debug!(node = %mac::full(&session.node()), phase = ?phase, "ota phase");
    }
    let mut stopped = false;
    // The upload's session, once one is dropped before the P4 verified it: the P4 holds it open,
    // and its SD log waits, until an `Abort` ends it.
    let mut abandoned = None;
    while sessions.iter().any(|session| session.outcome().is_none()) {
        let mut sends = Vec::new();
        tokio::select! {
            () = &mut stop, if !stopped => {
                stopped = true;
                if let Some(sender) = cache.take() {
                    abandoned = abandon(&sender);
                }
                let now = now();
                for session in sessions.iter_mut() {
                    sends.extend(session.cancel(now));
                }
            }
            _ = ticker.tick() => feed(sessions, OtaEvent::Tick, &mut sends),
            // The link wrote what the upload queued, so its next ops may go.
            () = written.changed(), if cache.as_ref().is_some_and(PacedSender::is_waiting) => {}
            event = link.recv() => match event {
                Some(LinkEvent::Message(BridgeToHost::Delivered { id })) => {
                    tracing::debug!(id, status = "delivered", "ota send result");
                    feed(sessions, OtaEvent::Delivery { id, delivered: true }, &mut sends);
                }
                Some(LinkEvent::Message(BridgeToHost::Undelivered { id, reason })) => {
                    tracing::debug!(id, status = ?reason, "ota send result");
                    let event = match reason {
                        Undelivered::NoImage => OtaEvent::NoImage { id },
                        _ => OtaEvent::Delivery { id, delivered: false },
                    };
                    feed(sessions, event, &mut sends);
                }
                Some(LinkEvent::Message(BridgeToHost::FromNode { slot, kind, body, .. })) => {
                    if kind == UpType::UpdateStatus.as_u8()
                        && tracing::enabled!(tracing::Level::DEBUG)
                        && let Ok(status) = UpdateStatus::decode(&body)
                    {
                        tracing::debug!(
                            %slot,
                            session = status.session,
                            state = ?status.state,
                            next_offset = status.next_offset,
                            "ota status"
                        );
                    }
                    feed(sessions, OtaEvent::FromNode { slot, kind, body: &body }, &mut sends);
                }
                Some(LinkEvent::Message(BridgeToHost::CacheImage(bytes))) => {
                    if let Some(sender) = &mut cache
                        && let Some(Op::Status(status)) = Op::decode(&bytes)
                    {
                        sender.on_status(&status);
                    }
                }
                Some(_) => {}
                None => {
                    let closed = Outcome::Failed(Failure::LinkClosed);
                    return Ok(sessions
                        .iter()
                        .map(|session| session.outcome().cloned().unwrap_or_else(|| closed.clone()))
                        .collect());
                }
            },
        }
        // Never polled once verified: it would go on to `Install`, which the cache refuses.
        if let Some(sender) = &cache {
            if sender.is_verified() {
                cache = None;
                let elapsed = started.elapsed();
                tracing::debug!(elapsed_ms = elapsed.as_millis(), "ota cache verified");
                report(FleetReport::Cached(elapsed));
                feed(sessions, OtaEvent::Cached, &mut sends);
            } else if let Stage::Failed(failure) = sender.stage() {
                abandoned = abandon(sender);
                cache = None;
                tracing::debug!(failure = ?failure, "ota cache failed");
                failed = Some(FleetError::Upload(failure));
                let now = now();
                for session in sessions.iter_mut() {
                    sends.extend(session.cancel(now));
                }
            }
        }
        let lost = Outcome::Failed(Failure::CacheLost);
        if failed.is_none() && sessions.iter().any(|session| session.outcome() == Some(&lost)) {
            tracing::debug!("ota cache lost");
            failed = Some(FleetError::CacheLost);
            let now = now();
            for session in sessions.iter_mut() {
                sends.extend(session.cancel(now));
            }
        }
        for cmd in sends {
            log_send(&cmd);
            if let Err(e) = link.send_urgent(cmd) {
                // The session's own timeouts resend it.
                tracing::warn!("dropping an update record: {e}");
            }
        }
        // Polled after every event, so the next op goes as soon as a status allows it.
        if let Some(sender) = &mut cache {
            let now = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if let Err(e) = sender.pump(link, now, HostToBridge::CacheImage) {
                // The upload's silence resends it.
                tracing::warn!("dropping an update record: {e}");
            }
        }
        for (i, (session, phase)) in sessions.iter().zip(&mut phases).enumerate() {
            let now_progress = session.progress();
            if now_progress.phase != *phase {
                *phase = now_progress.phase;
                tracing::debug!(
                    node = %mac::full(&session.node()),
                    phase = ?phase,
                    acked = now_progress.acked,
                    "ota phase"
                );
                if let Some(outcome) = session.outcome() {
                    let node = session.node();
                    tracing::debug!(node = %mac::full(&node), outcome = ?outcome, "ota outcome");
                }
            }
            report(FleetReport::Session(i, &now_progress));
        }
    }
    // Every session ended before the P4 verified the upload.
    if let Some(sender) = cache.take() {
        abandoned = abandon(&sender);
    }
    if let Some(session) = abandoned {
        let ended = pace::abort(link, session, HostToBridge::CacheImage, cache_status).await;
        tracing::debug!(session, ended, "ota cache aborted");
    }
    if let Some(failure) = failed {
        return Err(failure);
    }
    Ok(sessions.iter().filter_map(|session| session.outcome().cloned()).collect())
}

/// The session to end with an `Abort` for an upload given up on before the P4 verified it, or
/// `None` when the link stopped writing it ([`PacedSender::is_stalled`]), as the `Abort` would
/// wait behind the same stall.
fn abandon(sender: &PacedSender<'_>) -> Option<u8> {
    (!sender.is_stalled()).then(|| sender.session())
}

/// The status a [`BridgeToHost::CacheImage`] carries.
fn cache_status(message: &BridgeToHost) -> Option<UpdateStatus> {
    match message {
        BridgeToHost::CacheImage(bytes) => pace::status_in(bytes),
        _ => None,
    }
}

/// Hand `event` to every session still running, gathering what they send.
fn feed(sessions: &mut [OtaSession], event: OtaEvent<'_>, sends: &mut Vec<HostToBridge>) {
    let now = now();
    for session in sessions.iter_mut().filter(|session| session.outcome().is_none()) {
        sends.extend(session.handle(now, event));
    }
}

/// Log one update record at debug level.
fn log_send(cmd: &HostToBridge) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    match cmd {
        HostToBridge::ToNode { slot, id, kind, body } => {
            let kind = match DownMsg::decode(*kind, body) {
                Ok(DownMsg::UpdateBegin(_)) => "begin",
                Ok(DownMsg::UpdateCommit(_)) => "commit",
                Ok(DownMsg::UpdateAbort(_)) => "abort",
                Ok(DownMsg::UpdateConfirm(_)) => "confirm",
                _ => "other",
            };
            tracing::debug!(%slot, id, kind, len = body.len(), "ota send");
        }
        HostToBridge::ToNodeChunk { slot, id, offset, len, .. } => {
            tracing::debug!(%slot, id, kind = "chunk", offset, len, "ota send");
        }
        _ => {}
    }
}

/// Applied settings as `capture_settings` rows: applied rather than requested, because no-ops
/// belong to the engine.
///
/// A change takes its sequence number and time when first seen, and a full queue retries that same
/// row on later passes without blocking the engine. A refused retry is not a drop. A change is
/// counted as one store drop only once it is lost: replaced by a different change before it was
/// written, or still unwritten when the run ends. The sequence gap and that one drop expose the
/// missing transition; neither claims adoption.
#[derive(Debug, Default)]
struct SettingsLog {
    /// The last settings written.
    written: Option<CaptureSettings>,
    /// A change seen but not yet accepted by the store: its sequence, time and settings.
    pending: Option<(u64, i64, CaptureSettings)>,
    /// The sequence number the next change takes.
    next_sequence: u64,
}

impl SettingsLog {
    /// Offer the current settings once per pass, if they differ from the last written.
    fn record(&mut self, store: &Store, settings: CaptureSettings, now: Now) {
        if let Some((_, _, waiting)) = self.pending
            && waiting != settings
        {
            self.pending = None;
            store.count_dropped(1);
        }
        if self.pending.is_none() {
            if self.written == Some(settings) {
                return;
            }
            self.pending = Some((self.next_sequence, now.unix_ms, settings));
            self.next_sequence += 1;
        }
        let Some((sequence, at_ms, settings)) = self.pending else { return };
        if store.offer(Record::CaptureSettings { sequence, at_ms, settings }) {
            self.written = Some(settings);
            self.pending = None;
        }
    }

    /// Count a change still unwritten when the run ends as one drop.
    fn finish(self, store: &Store) {
        if self.pending.is_some() {
            store.count_dropped(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::engine::EngineConfig;
    use crate::store::{CaptureInfo, StoreConfig, open_readonly};
    use wartui_proto::plan::{ChannelPool, PlanSettings, Planner, SparseNodes};

    /// The even planner, which the bridge in these tests reports until a test changes it.
    const EVEN: PlanSettings =
        PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO };

    /// A bridge `Status` reporting `pool`, which is how the engine's pool changes.
    fn pool_status(pool: ChannelPool) -> Event {
        status(pool, None, EVEN)
    }

    /// A bridge `Status` reporting `pool`, the Bluetooth slot `ble` its planner picked and the
    /// `planner` it deals with.
    fn status(
        pool: ChannelPool,
        ble: Option<wartui_proto::bus::Slot>,
        planner: PlanSettings,
    ) -> Event {
        Event::Link(wartui_bridge::LinkEvent::Message(BridgeToHost::Status {
            rx_count: 0,
            dropped_tx: 0,
            uptime_ms: 0,
            rx_oversize: 0,
            queues: wartui_proto::link::QueueStats::new(),
            radio_link: wartui_proto::link::RadioLinkStats::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            pool,
            planner,
            scan: wartui_proto::fleet::ScanMode::Stopped,
            ble,
            present: 0,
            sd: None,
            bluetooth: Default::default(),
            health: Default::default(),
        }))
    }

    #[test]
    fn runtime_records_settings_when_applied_values_change() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("settings.db");
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let mut engine = FleetEngine::new(EngineConfig::default(), clock);
        let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), clock.unix_ms)
            .expect("store");
        let mut log = SettingsLog::default();
        log.record(&store, engine.capture_settings(), clock);
        log.record(&store, engine.capture_settings(), clock);
        assert_eq!(log.next_sequence, 1, "unchanged settings are not per-tick records");

        engine.handle(pool_status(ChannelPool::Us), clock);
        log.record(&store, engine.capture_settings(), clock);
        // The same pool again changes nothing.
        engine.handle(pool_status(ChannelPool::Us), clock);
        log.record(&store, engine.capture_settings(), clock);
        assert_eq!(log.next_sequence, 2);

        let reversed = Now { unix_ms: 999, ..clock };
        engine.handle(pool_status(ChannelPool::Eu), reversed);
        log.record(&store, engine.capture_settings(), reversed);
        let a3 = wartui_proto::bus::Slot::new(0, 2);
        engine.handle(status(ChannelPool::Eu, a3, EVEN), reversed);
        log.record(&store, engine.capture_settings(), reversed);
        // A planner change is a settings change, as a pool change is.
        let weighted = PlanSettings {
            planner: Planner::Weighted,
            sparse_nodes: SparseNodes::fixed(2).unwrap(),
        };
        engine.handle(status(ChannelPool::Eu, a3, weighted), reversed);
        log.record(&store, engine.capture_settings(), reversed);
        assert_eq!(log.next_sequence, 5);
        log.finish(&store);
        assert_eq!(store.close().lost(), 0);
        let conn = open_readonly(&path).expect("read-only");
        let mut stmt = conn
            .prepare("SELECT v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
            .expect("settings query");
        let values = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .expect("settings")
            .collect::<Result<Vec<_>, _>>()
            .expect("rows");
        assert_eq!(values.len(), 5);
        // No bridge has reported a pool or a planner yet.
        assert!(values[0].contains("pool=none;"));
        assert!(values[0].ends_with(";planner=none;sparse_nodes=none"), "{}", values[0]);
        assert!(values[1].contains("at_ms=1000;pool=us;"));
        assert!(values[1].ends_with(";planner=even;sparse_nodes=auto"), "{}", values[1]);
        assert!(values[2].contains("at_ms=999;pool=eu;"));
        assert!(values[3].contains("ble_slot=A3;"));
        assert!(values[4].ends_with(";planner=weighted;sparse_nodes=2"), "{}", values[4]);
    }

    /// A store whose one-slot queue is full, and the receiver that frees it.
    fn full_store(clock: Now) -> (Store, std::sync::mpsc::Receiver<Record>) {
        let (store, rx) = Store::detached(1);
        assert!(store.offer(Record::CaptureSettings {
            sequence: u64::MAX,
            at_ms: clock.unix_ms,
            settings: settings(clock),
        }));
        (store, rx)
    }

    fn settings(clock: Now) -> CaptureSettings {
        FleetEngine::new(EngineConfig::default(), clock).capture_settings()
    }

    /// Everything the store accepted after the filler, in order.
    fn written(rx: &std::sync::mpsc::Receiver<Record>) -> Vec<(u64, i64, CaptureSettings)> {
        rx.try_iter()
            .filter_map(|record| match record {
                Record::CaptureSettings { sequence, at_ms, settings } if sequence != u64::MAX => {
                    Some((sequence, at_ms, settings))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn runtime_writes_settings_once_without_drops_when_retry_succeeds() {
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let (store, rx) = full_store(clock);
        let applied = settings(clock);
        let mut log = SettingsLog::default();
        for pass in 0..5 {
            log.record(&store, applied, Now { unix_ms: 1000 + pass, ..clock });
        }
        assert_eq!(store.stats().dropped, 0, "a refused retry is not a drop");
        assert_eq!(log.next_sequence, 1, "retries reuse the sequence number");

        let _filler = rx.try_recv().expect("filler");
        log.record(&store, applied, Now { unix_ms: 2000, ..clock });
        log.record(&store, applied, Now { unix_ms: 2001, ..clock });
        log.finish(&store);
        assert_eq!(written(&rx), vec![(0, 1000, applied)], "first sighting's time is kept");
        assert_eq!(store.close().lost(), 0);
    }

    #[test]
    fn runtime_counts_one_drop_and_leaves_gap_when_unwritten_change_is_superseded() {
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let (store, rx) = full_store(clock);
        let first = settings(clock);
        let second = CaptureSettings { record_raw: !first.record_raw, ..first };
        let mut log = SettingsLog::default();
        for _ in 0..3 {
            log.record(&store, first, clock);
        }

        let _filler = rx.try_recv().expect("filler");
        let later = Now { unix_ms: 2000, ..clock };
        log.record(&store, second, later);
        log.record(&store, second, later);
        log.finish(&store);
        assert_eq!(written(&rx), vec![(1, 2000, second)], "sequence 0 is the gap");
        assert_eq!(store.close().dropped, 1);
    }

    #[test]
    fn runtime_counts_one_drop_when_change_is_unwritten_at_finish() {
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let (store, rx) = full_store(clock);
        let mut log = SettingsLog::default();
        for _ in 0..10 {
            log.record(&store, settings(clock), clock);
        }
        log.finish(&store);
        assert!(written(&rx).is_empty());
        assert_eq!(store.close().dropped, 1);
    }
}
