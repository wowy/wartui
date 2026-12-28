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
//! **A capture may have no link** ([`HostLink::None`](crate::record::HostLink::None)): one from the
//! host's own sources alone. The loop then runs on its timers and the commands, and its link branch
//! never completes: one that completed with nothing would end the capture as a closed link does.
//!
//! **A capture ends by stopping the scan.** When `stop` fires, [`drive`] tells the engine to stop
//! the P4's scan and turns every source off, and keeps reading until the P4 reports stopped or
//! [`QUIT_WAIT`] passes. Dropping the link at once could lose the frame, and the fleet would scan
//! on into the next run, which stops it again at its start. With no device connected there is
//! nobody to tell, so the capture ends at once.
//!
//! **A capture that ends itself takes that same path.** The engine asks for it when the disk is
//! nearly full ([`crate::engine::ActionBatch::stop`]), and [`quit`] answers that and `stop` alike,
//! so the P4 and the sources stop, the last batch commits and the capture is closed out either
//! way. The reason is the engine's to keep: a run told to stop first has none, and one already
//! ending itself keeps its own whatever arrives after.

mod settings;
mod update;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use wartui_bridge::{BridgeInfo, LinkEvent, LinkHandle};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{BridgeToHost, HostToBridge};

use crate::aid::{AidFiles, SavedAid};
use crate::engine::{
    AidAction, AidEvent, Command, Event, FleetEngine, HostSample, Now, Snapshot, StopReason,
    StorePeaks, StoreStats,
};
use crate::health::{Health, HealthReader};
use crate::record::SourceId;
use crate::source::{SILENT_AFTER, SightingFeed, SourceState};
use crate::space::FreeSpace;
use crate::store::{Store, StoreReport};
use crate::ubx;
use settings::SettingsLog;
pub use update::{FleetError, FleetReport, OTA_TICK, drive_fleet};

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
/// `link` is `None` for a capture with no device, whose engine is configured with
/// [`HostLink::None`](crate::record::HostLink::None). It has no `announced` bridge.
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
pub async fn drive<'link>(
    link: impl Into<Option<&'link mut LinkHandle>>,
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
        link.into(),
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
    run(Some(link), announced, None, engine, snapshot, commands, stop, health, None, Vec::new())
        .await;
}

/// The next event off `link`, or `None` once it closed. Without a link, never.
async fn next_event(link: Option<&mut LinkHandle>) -> Option<LinkEvent> {
    match link {
        Some(link) => link.recv().await,
        None => std::future::pending().await,
    }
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
    mut link: Option<&mut LinkHandle>,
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
            let link = link.as_deref()?;
            let core =
                link.reached().filter(|core| !core.compatible() && link.announced().is_none())?;
            Some(Event::Link(LinkEvent::Incompatible { core: *core, fresh: false }))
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
                event = next_event(link.as_deref_mut()) => match event {
                    Some(event) => Event::Link(event),
                    // The transport gave up. A cable falling out is different: it surfaces as
                    // `Disconnected` and reconnects.
                    None => break,
                },
            }
        };

        // What the stream reset, the stand-down and the snapshot each turn on. Read here because the
        // engine takes the event.
        let link_changed = matches!(
            event,
            Event::Link(
                LinkEvent::Connected(_)
                    | LinkEvent::Incompatible { .. }
                    | LinkEvent::Disconnected { .. }
            )
        );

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
            _ if link_changed => {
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
        let restands = link_changed || matches!(event, Event::Tick);
        let publish = restands || matches!(event, Event::Command(_));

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
        // Without a link the engine sends nothing.
        if let Some(link) = link.as_deref_mut() {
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
