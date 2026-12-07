//! A bridge and its nodes shown before any capture, the same way for every front end.
//!
//! **A watch is a session without a capture.** [`Watch::start`] builds the engine and spawns
//! `wartui_core::runtime::watch`, the loop a capture runs, with no store, and the task that follows
//! it. It creates no file: a capture file exists only once the operator starts a scan. The engine
//! starts nothing, so the fleet it shows is idle, and its records are counted and dropped. The front
//! end steers it through the session's [`Controls`], so the bridge's settings, a power-cycle, a
//! format and the pairing window take the path a running capture's take.
//!
//! **A watch that finds the bridge scanning stops it, once.** Over Bluetooth that scan is the
//! leftover of a host that died, and it fills the bridge's queue with sightings no capture takes.
//! After the stop is sent the watch never sends another, so a scan started from elsewhere runs.
//!
//! **[`Watch::stop`] gives the link back, open, with the bridge it still had announced**, as
//! [`Session::stop`](crate::session::Session::stop) does. A `Session` started on that link starts
//! caught up, as one started after `ops::park` does: the watch read every event, so no backlog
//! waits in the link to be read as a host that fell behind.
//!
//! `ops::park` stays for a front end that does not watch: the binding's `Link` parks its link.

use std::sync::Arc;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use wartui_bridge::{BridgeInfo, LinkHandle};
use wartui_core::engine::{Command, EngineConfig, FleetEngine, Snapshot, StoreStats};
use wartui_core::health::HealthReader;
use wartui_core::position::PositionChain;
use wartui_core::record::HostLink;
use wartui_core::runtime::{self, COMMAND_QUEUE, now};
use wartui_core::ubx;
use wartui_proto::fleet::ScanMode;

use crate::session::{Controls, Panicked, follow};
use crate::settings::{Settings, excluded_ssid_bytes};

/// A running watch.
#[derive(Debug)]
pub struct Watch {
    snapshots: watch::Receiver<Arc<Snapshot>>,
    controls: Controls,
    stop: oneshot::Sender<()>,
    task: JoinHandle<LinkHandle>,
    follow: JoinHandle<()>,
}

/// What a stopped watch leaves.
#[derive(Debug)]
pub struct WatchEnd {
    /// The link the watch ran over, still open.
    pub link: LinkHandle,
    /// The bridge the link still had announced when the watch stopped, or `None` when the link
    /// was down. Hand it to the next `Session::start` with the link.
    pub bridge: Option<BridgeInfo>,
}

impl Watch {
    /// Build the engine, and spawn the watch and the task that follows it. Call it inside a tokio
    /// runtime.
    ///
    /// It refuses nothing. Over a link heard as incompatible the engine shows the fault, as a
    /// capture's does.
    ///
    /// `over` is the link's kind, `None` under the simulator, and sets how much lag the engine
    /// reads as a host behind. `announced` is the bridge `link` announced before this watch, as
    /// `Session::start` takes it, and is remembered as a session remembers it. `health` is read
    /// once per host sample, for the snapshot alone.
    #[must_use]
    pub fn start(
        link: LinkHandle,
        over: Option<HostLink>,
        announced: Option<BridgeInfo>,
        position: PositionChain,
        health: Option<HealthReader>,
        settings: Settings,
    ) -> Self {
        let started = now();
        let saved = settings.saved();
        let engine = FleetEngine::new(
            EngineConfig {
                auto_start: false,
                position,
                link: over,
                // What a settings form is seeded from, so the saved list, not an empty one.
                excluded_ssids: excluded_ssid_bytes(&saved.excluded_ssids).collect(),
                gps_rate_hz: saved.gps.bridge_rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ),
                ..EngineConfig::default()
            },
            started,
        );

        if let Some(bridge) = &announced {
            settings.remember_announced(bridge.mac);
        }
        let (snapshot_tx, snapshots) =
            watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
        let (stop, stop_rx) = oneshot::channel();
        let (commands, command_rx) = mpsc::channel(COMMAND_QUEUE);
        let controls = Controls::new(commands, settings);
        let task = tokio::spawn(async move {
            let mut link = link;
            runtime::watch(&mut link, announced, engine, snapshot_tx, command_rx, stop_rx, health)
                .await;
            link
        });
        let follow = tokio::spawn(follow(controls.clone(), snapshots.clone(), stop_once()));
        Self { snapshots, controls, stop, task, follow }
    }

    /// The watch's latest snapshot, and each one after it. The channel starts with the engine's
    /// first.
    #[must_use]
    pub fn snapshots(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.snapshots.clone()
    }

    /// What a front end steers the bridge with.
    #[must_use]
    pub fn controls(&self) -> Controls {
        self.controls.clone()
    }

    /// Stop the watch, which leaves the scan as it is, and give the link back with the bridge it
    /// still has announced.
    ///
    /// # Errors
    /// [`Panicked`] when a watch task panicked.
    pub async fn stop(self) -> Result<WatchEnd, Panicked> {
        // A watch whose link closed has ended already, and has nothing to stop.
        let _ = self.stop.send(());
        let link = self.task.await.map_err(Panicked)?;
        // The watch dropped its snapshot channel on the way out, which ends this one.
        self.follow.await.map_err(Panicked)?;
        // The watch's last snapshot, which it publishes on the way out.
        let last = self.snapshots.borrow().clone();
        let bridge = last.bridge.clone().filter(|_| last.link_up);
        Ok(WatchEnd { link, bridge })
    }
}

/// The stop-once rule: [`Command::StopScan`] on the first snapshot that shows the bridge up and
/// scanning, tried again on the next while the queue is full, and never after one is sent.
// Over Bluetooth such a scan is a dead host's leftover, and it fills the bridge's queue with
// sightings no capture takes.
fn stop_once() -> impl FnMut(&Controls, &Snapshot) + Send + 'static {
    let mut sent = false;
    move |controls, snapshot| {
        let scanning = matches!(snapshot.scan, Some(ScanMode::Wifi | ScanMode::WifiBluetooth));
        if !sent && snapshot.link_up && scanning {
            sent = controls.command(Command::StopScan).is_ok();
        }
    }
}
