//! A capture, assembled and run the same way for every front end.
//!
//! **A session owns the capture.** [`Session::start`] creates the store, builds the engine and
//! spawns two tasks: the capture, `wartui_core::runtime::drive`, and the task that follows it.
//! The front end keeps what is its own: which link reaches the bridge and opening it, the position
//! tiers and their order, and the view. It steers the capture through [`Controls`], and reads it
//! through [`Session::snapshots`].
//!
//! **What a capture needs on every snapshot happens whether or not a view is drawing.** The follow
//! task runs [`Controls::follow`] on the first snapshot, on every change, and when a front end
//! shows or hides the receiver's sky: it saves the bridge the transport remembered or forgot and
//! the link a bridge announced itself over, and asks the bridge's receiver for its sky lists only
//! while a front end shows them. A view that stops drawing changes none of it.
//!
//! **The rate reaches every receiver read.** The engine sets the bridge's receiver. Each receiver
//! on a host port is asked for the session's rate as the capture starts ([`Gps::want_rate`]), and
//! [`Controls`] holds them, so a moved `gps update rate` row and a sky on screen reach them too.
//! Their readers write it (`wartui-desktop`'s `gps`).
//!
//! **[`Session::stop`] is the one way out.** It stops the capture, whose engine stops the scan
//! first, and waits for the store's last batch to commit and the capture's end time to be written,
//! so a stopped capture is a complete database. It then gives the link back, open, with the bridge
//! it still had announced, so a phone can go on to update or start another capture over the one
//! connection: the transport announces a bridge once per life, so the next capture is handed the
//! announcement rather than waiting for one. A start that is refused gives the link back too. The
//! stop also gives what the capture counted ([`SessionEnd::stats`]), read from its last snapshot,
//! so no front end has to keep one of its own.
//!
//! **A capture may have no device.** One started with no link takes sightings from the host's own
//! sources alone (`docs/sources.md` § "A capture with no device"). Whether there is a link settles
//! it, so the capture can neither claim a device it never had nor lose one it has: with none it
//! records and runs [`HostLink::None`], whatever [`SessionConfig::link`] says. It is never a
//! fallback for a device that does not answer, which could hide a loose cable: the front end
//! starts one with no link because the operator chose it. A stand-in link that never connects
//! would show a fault for a device nobody expects.
//!
//! **With no device, a scan with nothing to run it is refused before the store exists**
//! ([`Refusal::NoSource`]), by the rule in [`missing_source`], which a front end can ask first. It
//! asks only what is configured. A source that is refused or has its radio off shows its state and
//! ends nothing, as beside a device.
//!
//! **A link heard as incompatible is refused before the store exists.** A bridge whose last `Ready`
//! this host read only for its frozen core takes no capture, so a front end that waited on it is
//! told why ([`Refusal::Incompatible`]) with no capture file left behind, the link dropped since or
//! not (`LinkHandle::heard_incompatible`). A link not yet read, as `run` hands one, has heard
//! nothing: there the capture starts, and its engine shows the fault.
//!
//! **A start on a nearly full disk is refused before the store exists too** ([`Refusal::NoSpace`]):
//! it would end at its first sample. A capture whose disk runs short later ends itself, through the
//! path a stop takes (`wartui_core::runtime`), so its snapshots end unasked.
//! [`Session::stop`] then waits for the same close and says why ([`SessionEnd::reason`]), so a front
//! end calls it however the capture ended.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::{JoinError, JoinHandle};
use wartui_bridge::{BridgeCore, BridgeInfo, LinkHandle};
use wartui_core::aid::AidFiles;
use wartui_core::engine::{Command, EngineConfig, FleetEngine, Snapshot, StopReason, StoreStats};
use wartui_core::gps::Gps;
use wartui_core::health::HealthReader;
use wartui_core::position::PositionChain;
use wartui_core::record::{HostLink, SourceId, SourceRadio};
use wartui_core::runtime::{COMMAND_QUEUE, Ended, drive, now};
use wartui_core::source::SightingFeed;
use wartui_core::space::{FreeSpace, RESERVE};
use wartui_core::store::{
    CaptureInfo, CaptureProvenance, Store, StoreConfig, StoreError, StoreReport,
};

use crate::settings::{
    self, Applied, Busy, SaveError, Settings, SettingsEdit, excluded_ssid_bytes,
};
use crate::view::CaptureStats;

/// The build a capture records as its provenance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostBuild {
    /// The front end's package version.
    pub host_version: Option<String>,
    /// The short git hash it was built from.
    pub host_commit: Option<String>,
    /// Its release tag, when it is a tagged build.
    pub release_tag: Option<String>,
}

/// What a capture is started with. The front end decides all of it.
#[derive(Debug)]
pub struct SessionConfig {
    /// Where the capture goes, and the store's tuning.
    pub store: StoreConfig,
    /// The free space on the disk the capture goes on ([`DiskSpace`](crate::disk::DiskSpace)).
    pub space: Box<dyn FreeSpace>,
    /// The operator's notes on the capture.
    pub notes: Option<String>,
    /// Whether the capture holds test data, which is never uploaded.
    pub test_data: bool,
    /// The link the host reaches the bridge over, or `None` under the simulator. Read only when
    /// the capture is started with a link: one started with none records [`HostLink::None`]. Never
    /// [`HostLink::None`] beside a link, whose bridge the capture would ignore.
    pub link: Option<HostLink>,
    /// Where each record is, tier by tier, in the order the front end built them.
    pub position: PositionChain,
    /// The capture's scan type, picked at its start and held for the run: `true` scans Wi-Fi and
    /// Bluetooth, `false` Wi-Fi only.
    pub bluetooth: bool,
    /// Whether the scan waits for a GPS fix before it starts.
    pub wait_for_fix: bool,
    /// Whether each bridge frame is stored raw beside what it decoded to.
    pub record_raw: bool,
    /// Whether the run asks a node found deaf on a channel to calibrate again, once per node
    /// ([`EngineConfig::recover_deaf`]). The Pager and the phone always do; `wartui run
    /// --keep-deaf` does not.
    pub recover_deaf: bool,
    /// The Wi-Fi networks never captured, as the settings hold them.
    pub excluded_ssids: Vec<String>,
    /// The GPS receiver's rate, in hertz: the bridge's and each one on a host port.
    pub gps_rate_hz: u8,
    /// Where the bridge receiver's navigation database is kept between runs, one file per bridge,
    /// to give it a warm start. `None` keeps none.
    pub gps_aid_dir: Option<PathBuf>,
    /// Whether the host's clock is right, so the receiver may be given the time with its
    /// database.
    pub clock_trusted: bool,
    /// The build recorded as the capture's provenance. `None` records none, and no initial
    /// settings either.
    pub build: Option<HostBuild>,
    /// The receivers on the host the capture takes sightings from beside the fleet, each with an
    /// id of its own from 2 up (`docs/sources.md`). They scan only while the run wants them.
    pub sources: Vec<SightingFeed>,
    /// The one among [`Self::sources`] that has the run's Bluetooth, for the whole run, so the
    /// fleet scans Wi-Fi alone. Read only in a run started with Bluetooth. With no device it has to
    /// name one there ([`missing_source`]).
    pub bluetooth_source: Option<SourceId>,
}

/// A running capture.
#[derive(Debug)]
pub struct Session {
    snapshots: watch::Receiver<Arc<Snapshot>>,
    controls: Controls,
    stop: oneshot::Sender<()>,
    capture: JoinHandle<(Ended, Option<LinkHandle>)>,
    follow: JoinHandle<()>,
}

/// What a stopped capture leaves.
#[derive(Debug)]
pub struct SessionEnd {
    /// What the store's writer did.
    pub report: StoreReport,
    /// The link the capture ran over, still open, or `None` when it was started with none.
    pub link: Option<LinkHandle>,
    /// The bridge the link still had announced when the capture stopped, or `None` when the link
    /// was down. Hand it to the next [`Session::start`] with the link.
    pub bridge: Option<BridgeInfo>,
    /// Why the capture ended itself, or `None` when it was stopped or its link closed.
    pub reason: Option<StopReason>,
    /// What the capture counted, as of its last snapshot, however it ended.
    pub stats: CaptureStats,
}

/// A capture that did not start, and the link it would have run over, if any, still open.
#[derive(Debug)]
pub struct Refused {
    /// Why it did not start.
    pub reason: Refusal,
    /// Boxed, since the handle is large and an error travels by value. `None` when it was started
    /// with none.
    pub link: Option<Box<LinkHandle>>,
}

/// Why a capture did not start.
#[derive(Debug)]
pub enum Refusal {
    /// The store could not be created.
    Store(StoreError),
    /// The link's last `Ready` was a bridge's this host reads only for its frozen core: another
    /// major, or another build of this one. No store was created.
    Incompatible(BridgeCore),
    /// The disk has less free than a capture leaves ([`RESERVE`]). No store was created.
    NoSpace {
        /// The bytes free.
        free: u64,
    },
    /// The capture has no device, and no source for part of its scan type ([`missing_source`]). No
    /// store was created.
    NoSource(MissingSource),
}

/// The source a capture with no device lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingSource {
    /// A Wi-Fi or cell source, one of which every scan type needs.
    WifiOrCell,
    /// The Bluetooth source a Wi-Fi and Bluetooth run needs.
    Bluetooth,
}

/// What a capture with no device lacks to scan with the sources on `radios`, or `None` when it can
/// start. Every run needs Wi-Fi or cells to hear, and one started with `bluetooth` a Bluetooth
/// source too. A front end asks before it offers the start, and [`Session::start`] asks again.
#[must_use]
pub fn missing_source(
    radios: impl IntoIterator<Item = SourceRadio>,
    bluetooth: bool,
) -> Option<MissingSource> {
    let (mut wifi_or_cell, mut has_bluetooth) = (false, false);
    for radio in radios {
        match radio {
            SourceRadio::Wifi | SourceRadio::Cellular => wifi_or_cell = true,
            SourceRadio::Bluetooth => has_bluetooth = true,
        }
    }
    if !wifi_or_cell {
        Some(MissingSource::WifiOrCell)
    } else if bluetooth && !has_bluetooth {
        Some(MissingSource::Bluetooth)
    } else {
        None
    }
}

/// [`missing_source`] of `config`. A Bluetooth source counts only when
/// [`SessionConfig::bluetooth_source`] names it, since no fleet takes the job from one unnamed.
fn lacks_source(config: &SessionConfig) -> Option<MissingSource> {
    let usable = config.sources.iter().map(SightingFeed::info).filter(|source| {
        source.radio != SourceRadio::Bluetooth || config.bluetooth_source == Some(source.id)
    });
    missing_source(usable.map(|source| source.radio), config.bluetooth)
}

/// A session's task panicked, so its capture may not have saved completely, or a
/// [`Watch`](crate::watch::Watch)'s did.
#[derive(Debug, thiserror::Error)]
#[error("a session task panicked")]
pub struct Panicked(#[source] pub(crate) JoinError);

impl Session {
    /// Create the store, build the engine, and spawn the capture and the task that follows it.
    /// A capture starts the scan, and stops it when it ends. Call it inside a tokio runtime.
    ///
    /// `link` reaches the device, and `None` starts a capture with no device, from
    /// [`SessionConfig::sources`] alone.
    ///
    /// `announced` is the bridge `link` announced before this capture: `None` for a link not yet
    /// read from, which is what `run` and `bench` hold, and `Some` for one a front end waited on
    /// for its `Ready` (`ops::ready`) or a [`SessionEnd`] gave back. A transport remembers a
    /// bridge only as it connects, so an announced bridge is remembered here when remembering
    /// is on and holds none: the switch turned on after the link connected. It is not read with no
    /// link.
    ///
    /// `health` is read once per host sample for the host's own health; `None` records nothing.
    ///
    /// # Errors
    /// [`Refused`], with the link, when the link was heard as incompatible
    /// ([`Refusal::Incompatible`]), a capture with no device lacks a source
    /// ([`Refusal::NoSource`]), the disk is nearly full ([`Refusal::NoSpace`]) or the store cannot
    /// be created ([`Refusal::Store`]). A capture that exists already is refused.
    pub fn start(
        mut config: SessionConfig,
        link: impl Into<Option<LinkHandle>>,
        announced: Option<BridgeInfo>,
        health: Option<HealthReader>,
        settings: Settings,
    ) -> Result<Self, Refused> {
        let link: Option<LinkHandle> = link.into();
        // Boxed only on the way out, since the handle is large.
        let refused =
            |reason, link: Option<LinkHandle>| Err(Refused { reason, link: link.map(Box::new) });
        // The bridge is the link's, so with no link there is none.
        let announced = announced.filter(|_| link.is_some());
        if announced.is_none()
            && let Some(&core) = link.as_ref().and_then(LinkHandle::heard_incompatible)
        {
            return refused(Refusal::Incompatible(core), link);
        }
        if link.is_none()
            && let Some(missing) = lacks_source(&config)
        {
            return refused(Refusal::NoSource(missing), link);
        }
        if let Some(free) = config.space.free_bytes().filter(|free| *free < RESERVE) {
            return refused(Refusal::NoSpace { free }, link);
        }
        let started = now();
        let receivers = config.position.host_receivers();
        for gps in &receivers {
            gps.want_rate(config.gps_rate_hz);
        }
        let info = CaptureInfo {
            notes: config.notes,
            simulated: config.test_data,
            link: if link.is_some() { config.link } else { Some(HostLink::None) },
            recover_deaf: config.recover_deaf,
        };
        let engine = FleetEngine::new(
            EngineConfig {
                auto_start: true,
                start_bluetooth: config.bluetooth,
                wait_for_fix: config.wait_for_fix,
                record_raw: config.record_raw,
                recover_deaf: config.recover_deaf,
                position: config.position,
                excluded_ssids: excluded_ssid_bytes(&config.excluded_ssids).collect(),
                gps_rate_hz: config.gps_rate_hz,
                link: info.link,
                gps_aid: config.gps_aid_dir.map(AidFiles::new),
                clock_trusted: config.clock_trusted,
                sources: config.sources.iter().map(SightingFeed::info).collect(),
                bluetooth_source: config.bluetooth_source,
                ..EngineConfig::default()
            },
            started,
        );
        let store = match config.build {
            Some(build) => {
                let provenance = CaptureProvenance {
                    host_version: build.host_version,
                    host_commit: build.host_commit,
                    release_tag: build.release_tag,
                    initial_settings: Some(engine.capture_settings()),
                };
                Store::create_with_provenance(&config.store, &info, started.unix_ms, &provenance)
            }
            None => Store::create(&config.store, &info, started.unix_ms),
        };
        let store = match store {
            Ok(store) => store,
            Err(error) => return refused(Refusal::Store(error), link),
        };

        if let Some(bridge) = &announced {
            settings.remember_announced(bridge.mac);
        }
        let (snapshot_tx, snapshots) =
            watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
        let (stop, stop_rx) = oneshot::channel();
        let (commands, command_rx) = mpsc::channel(COMMAND_QUEUE);
        let controls = Controls::new(commands, settings, receivers);
        let capture = tokio::spawn(async move {
            let mut link = link;
            let ended = drive(
                link.as_mut(),
                announced,
                store,
                engine,
                snapshot_tx,
                command_rx,
                stop_rx,
                health,
                Some(config.space),
                config.sources,
            )
            .await;
            (ended, link)
        });
        let follow = tokio::spawn(follow(controls.clone(), snapshots.clone()));
        Ok(Self { snapshots, controls, stop, capture, follow })
    }

    /// The capture's latest snapshot, and each one after it. The channel starts with the
    /// engine's first.
    #[must_use]
    pub fn snapshots(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.snapshots.clone()
    }

    /// What a front end steers the capture with.
    #[must_use]
    pub fn controls(&self) -> Controls {
        self.controls.clone()
    }

    /// Stop the capture, whose engine stops the scan first, wait for the last batch to commit,
    /// and give the link back, if it had one, with the bridge it still has announced. A
    /// capture that ended already, or is ending itself, is waited for the same way.
    ///
    /// # Errors
    /// [`Panicked`] when a session task panicked.
    pub async fn stop(self) -> Result<SessionEnd, Panicked> {
        // A capture whose link closed, or that ended itself, has nothing to stop.
        let _ = self.stop.send(());
        let (Ended { report, reason }, link) = self.capture.await.map_err(Panicked)?;
        // The capture dropped its snapshot channel on the way out, which ends this one.
        self.follow.await.map_err(Panicked)?;
        // The capture's last snapshot, which it publishes on the way out.
        let last = self.snapshots.borrow().clone();
        let bridge = last.bridge.clone().filter(|_| last.link_up);
        let stats = CaptureStats::of(&last);
        Ok(SessionEnd { report, link, bridge, reason, stats })
    }
}

/// Follow the capture: [`Controls::follow`] on the first snapshot, on every change and when the
/// sky's visibility changes, until the capture ends.
pub(crate) async fn follow(controls: Controls, mut snapshots: watch::Receiver<Arc<Snapshot>>) {
    loop {
        let snapshot = snapshots.borrow_and_update().clone();
        controls.follow(&snapshot);
        tokio::select! {
            changed = snapshots.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            () = controls.sky.changed.notified() => {}
        }
    }
}

/// What a front end steers a running capture with. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Controls {
    commands: mpsc::Sender<Command>,
    settings: Settings,
    sky: Arc<Sky>,
    /// The capture's receivers on a host port, which the engine does not set.
    receivers: Arc<[Gps]>,
}

/// Whether a front end shows the receiver's sky, and what the engine was last asked for.
#[derive(Debug, Default)]
struct Sky {
    /// Whether a front end is showing the sky.
    visible: AtomicBool,
    /// What the engine was last told: off, as it starts.
    sent: AtomicBool,
    /// Woken when [`Self::visible`] changes, so the follow task does not wait out a tick.
    changed: Notify,
}

impl Controls {
    /// Controls sending on `commands`, saving through `settings` and setting `receivers`, the
    /// receivers on a host port: a session's, and a front end's tests', which read the other end
    /// of `commands`.
    #[must_use]
    pub fn new(commands: mpsc::Sender<Command>, settings: Settings, receivers: Vec<Gps>) -> Self {
        Self { commands, settings, sky: Arc::default(), receivers: receivers.into() }
    }

    /// Send `command` to the engine.
    ///
    /// # Errors
    /// [`Busy`] when the engine takes no command: its queue is full, or it has stopped.
    pub fn command(&self, command: Command) -> Result<(), Busy> {
        self.commands.try_send(command).map_err(|_| Busy)
    }

    /// Put `edit`'s rows in force and save them ([`settings`]'s rules). A moved rate reaches the
    /// receivers on a host port as well as the engine.
    ///
    /// # Errors
    /// [`Busy`] when the engine takes no command, and then nothing is sent, switched or saved.
    pub fn apply(&self, edit: &SettingsEdit, snapshot: &Snapshot) -> Result<Applied, Busy> {
        settings::apply(edit, snapshot, &self.commands, &self.settings, &self.receivers)
    }

    /// Put `ssids` in force as the excluded list, and save only them.
    ///
    /// # Errors
    /// [`Busy`] when the engine takes no command, and then nothing is saved.
    pub fn apply_excluded(&self, ssids: &[String]) -> Result<Result<String, SaveError>, Busy> {
        settings::apply_excluded(ssids, &self.commands, &self.settings)
    }

    /// The settings these controls save through.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Whether a front end is showing the receiver's sky. The session asks the bridge's receiver
    /// for its sky lists only while one is, and only while the receiver read is the bridge's. Each
    /// receiver on a host port is asked at once.
    pub fn show_sky(&self, visible: bool) {
        for gps in self.receivers.iter() {
            gps.want_sky(visible);
        }
        if self.sky.visible.swap(visible, Ordering::Relaxed) != visible {
            self.sky.changed.notify_one();
        }
    }

    /// What the session does on every snapshot: save the bridge and the link as the settings
    /// say, and ask for the bridge receiver's sky lists when what is wanted changed. A full queue
    /// is tried again on the next call.
    pub fn follow(&self, snapshot: &Snapshot) {
        self.settings.follow(snapshot);
        let wanted = self.sky.visible.load(Ordering::Relaxed)
            && snapshot.gps.as_ref().is_some_and(|gps| gps.via_bridge);
        if wanted != self.sky.sent.load(Ordering::Relaxed)
            && self.commands.try_send(Command::SetGpsSky(wanted)).is_ok()
        {
            self.sky.sent.store(wanted, Ordering::Relaxed);
        }
    }
}
