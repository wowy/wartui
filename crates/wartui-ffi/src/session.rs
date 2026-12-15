//! A capture, started over a [`Link`] and followed as a stream of views.
//!
//! `wartui_app::session` assembles and runs the capture: the store, the engine, the follow task
//! that saves the bridge and the link. [`Session::start`] builds what `wartui run` builds for it,
//! from what the phone gives: the position tiers in `wartui_app::position`'s order, the fix wait,
//! the saved excluded list and receiver rate, and the link to save. A capture over the simulator,
//! or placed by a typed-in position, is test data; the phone cannot say otherwise.
//!
//! **[`Session::start`] is async.** It takes the link back from the task that reads it while idle
//! (`link.rs`), and creates the store, which is disk I/O. Both run on the library's runtime, so
//! the phone's thread only awaits them. The link is lent for as long as that work runs.
//!
//! **Views are numbered.** A task on the library's runtime turns each snapshot into a `View` with
//! the next `seq`, the first 1, so [`Session::next_view`] waits for one newer than the phone last
//! drew and hands it the latest, skipping any it was too slow for. The stream ends with the
//! capture, and [`Session::stop`] returns once its last view is numbered.
//!
//! **Steering.** [`Session::apply`] and [`Session::apply_excluded`] are a settings screen's,
//! through `Controls::apply`, which compares the edit against the capture's latest snapshot and
//! saves what it puts in force (`settings.rs`). The other commands are those the terminal sends
//! outside its settings modal: [`Session::start_without_fix`], [`Session::power_cycle`] and
//! [`Session::format_sd`]. The bridge's answer to the last two arrives in `View::answers`.
//!
//! **A capture ends itself when its storage runs short**, read from the directory its file goes in,
//! so the phone supplies nothing. Its views end as a closed link's do, and [`Session::stop`] says
//! why in [`CaptureEnd::reason`].
//!
//! **The link goes back on every way out.** [`Session::stop`] commits the last batch and gives
//! the `Link` back, parked, with the bridge it still had announced, so the next capture starts on
//! the one connection. A start the store refuses gives it back too. A session the phone lets go
//! of without `stop` is stopped the same way in the background. Its stop channel's sender
//! dropped would end the capture as a stop does, but the link would go with it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;
use tokio::task::JoinHandle;
use wartui_app::disk::DiskSpace;
use wartui_app::position::{Fixed, Sources};
use wartui_app::session::{
    Controls, HostBuild, Refusal, Refused, Session as Capture, SessionConfig,
};
use wartui_app::settings::{self as app, Busy, Link as Over, SsidRefusal};
use wartui_app::view::View;
use wartui_core::engine::{Command, Snapshot, StopReason};
use wartui_core::gps::Gps;
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::store::{StoreConfig, StoreError, StoreReport};
use wartui_core::ubx;
use wartui_proto::bus::{Slot, Version};
use wartui_proto::link::{BRIDGE_VERSION, Standing};

use crate::feeds::{HealthFeed, LocationFeed};
use crate::link::{Link, LinkError};
use crate::runtime::spawn;
use crate::settings::{Saved, Settings, SettingsEdit, chain, check_excluded};

/// The build a capture records as its provenance.
#[uniffi::remote(Record)]
pub struct HostBuild {
    /// The app's version.
    pub host_version: Option<String>,
    /// The short git hash it was built from.
    pub host_commit: Option<String>,
    /// Its release tag, when it is a tagged build.
    pub release_tag: Option<String>,
}

/// A typed-in position.
#[uniffi::remote(Record)]
pub struct Fixed {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
    /// Meters above mean sea level, if given.
    pub alt: Option<f64>,
}

/// What a capture is started with.
#[derive(Debug, Clone, uniffi::Record)]
pub struct CaptureConfig {
    /// Where the capture's database goes. It must not exist.
    pub db_path: String,
    /// The operator's notes on the capture.
    pub notes: Option<String>,
    /// Whether each bridge frame is stored raw beside what it decoded to.
    pub record_raw: bool,
    /// The app's build, recorded as the capture's provenance.
    pub build: Option<HostBuild>,
    /// A directory the app keeps for the bridge GPS receiver's navigation database between
    /// captures, one file per bridge, so its first fix comes sooner. `None` keeps none.
    #[uniffi(default)]
    pub gps_aid_dir: Option<String>,
    /// The scan mode the capture starts in: `Some(true)` scans Wi-Fi and Bluetooth, `Some(false)`
    /// Wi-Fi only. `None` keeps what the bridge does, or Wi-Fi from stopped.
    #[uniffi(default)]
    pub bluetooth: Option<bool>,
}

/// Where the rows' positions come from.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PositionSources {
    /// Read the bridge's own receiver.
    pub bridge_receiver: bool,
    /// The platform's location services.
    pub location: Option<Arc<LocationFeed>>,
    /// A typed-in position, which marks the capture as test data.
    pub fixed: Option<Fixed>,
}

/// One view, numbered.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Viewed {
    /// Its place in the session's views, the first 1.
    pub seq: u64,
    pub view: View,
}

/// What a stopped capture wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CaptureEnd {
    /// Rows written.
    pub written: u64,
    /// Rows dropped by a full queue alone. The rows lost in all are these and `failed`.
    pub dropped: u64,
    /// Rows lost to failed writes, as on a full disk.
    pub failed: u64,
    /// Why the capture ended itself, or `None` when it did not.
    pub reason: Option<StopReason>,
}

/// Why a capture did not start.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum StartError {
    /// Another session holds the link.
    #[error("another session holds the link")]
    LinkInUse,
    /// The link is closed.
    #[error("the link is closed")]
    LinkClosed,
    /// A file is at `path` already: a capture holds one run.
    #[error("{path} exists")]
    Exists { path: String },
    /// The store could not be created.
    #[error("the store did not open: {detail}")]
    Store { detail: String },
    /// `free` bytes of storage are left, under what a capture stops at. No file was created.
    #[error("too little space to start a capture: {free} bytes free")]
    NoSpace { free: u64 },
    /// The link's bridge shares only the frozen core with this library: `bridge` is its firmware,
    /// `host` the one this library builds, and `standing` another major or another build. No store
    /// was created; `updateBridge` updates it.
    #[error("the device {bridge:?} shares only the frozen core with this library")]
    Incompatible { bridge: Version, host: Version, standing: Standing },
}

/// Why a stop did not end a capture.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum StopError {
    /// The capture was stopped already.
    #[error("the capture was stopped already")]
    AlreadyStopped,
    /// A capture task panicked, so the capture may not have closed out. The link is closed.
    #[error("a capture task panicked")]
    Panicked,
}

/// Why the capture did not take a command, or a settings edit was refused. Nothing is sent or
/// saved.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SteerError {
    /// The engine takes no command: its queue is full, or the capture has stopped.
    #[error("the capture takes no command")]
    Busy,
    /// The fan duty is past [`settings_limits`](crate::settings_limits)' `fan_duty_pct_max`.
    #[error("fan duty {pct} is out of range")]
    FanDuty { pct: u8 },
    /// The sparse node count is outside 1 to
    /// [`settings_limits`](crate::settings_limits)' `sparse_nodes_max`.
    #[error("{count} sparse nodes is out of range")]
    SparseNodes { count: u8 },
    /// The receiver rate is outside [`settings_limits`](crate::settings_limits)' range.
    #[error("{hz} Hz is out of range")]
    GpsRate { hz: u8 },
    /// The first entry of the excluded list that cannot join it, and why.
    #[error("SSID {ssid:?} cannot be excluded: {refusal:?}")]
    ExcludedSsid { ssid: String, refusal: SsidRefusal },
    /// `slot` names no node-bus slot.
    #[error("slot {slot} names no slot")]
    NoSuchSlot { slot: u8 },
}

impl From<Busy> for SteerError {
    fn from(Busy: Busy) -> Self {
        Self::Busy
    }
}

/// What [`Session::apply`] did beyond sending the edit's moved rows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Applied {
    /// The remember switch, `Some` when it changed.
    pub remember: Option<bool>,
    /// Whether the wait-for-fix row moved. It lives only in the store, so it changes nothing
    /// unless the save lands.
    pub wait_for_fix_moved: bool,
    /// What the save came to. The rows are in force either way.
    pub saved: Saved,
}

impl From<app::Applied> for Applied {
    fn from(applied: app::Applied) -> Self {
        let app::Applied { remember, wait_for_fix_moved, saved } = applied;
        Self { remember, wait_for_fix_moved, saved: saved.into() }
    }
}

/// A running capture.
#[derive(Debug, uniffi::Object)]
pub struct Session {
    link: Arc<Link>,
    /// The capture, until it is stopped.
    running: Mutex<Option<Running>>,
    controls: Controls,
    /// The capture's latest snapshot, which an edit is compared against.
    snapshots: watch::Receiver<Arc<Snapshot>>,
    views: watch::Receiver<Viewed>,
}

#[uniffi::export]
impl Session {
    /// Start a capture over `link`, which the session holds until it stops.
    ///
    /// # Errors
    /// [`StartError::LinkInUse`] or [`StartError::LinkClosed`] for a link not idle, and
    /// [`StartError::Exists`] or [`StartError::Store`] when the store cannot be created,
    /// [`StartError::NoSpace`] when too little storage is left for one, and
    /// [`StartError::Incompatible`] for a link whose bridge this library cannot capture over,
    /// each of which leaves the link as it was. [`StartError::LinkClosed`] too when the start's
    /// work panicked, which takes the link with it.
    #[uniffi::constructor]
    pub async fn start(
        config: CaptureConfig,
        link: Arc<Link>,
        settings: Arc<Settings>,
        position: PositionSources,
        health: Option<Arc<HealthFeed>>,
    ) -> Result<Arc<Self>, StartError> {
        let lent = Arc::clone(&link);
        // On the runtime: the store's creation is disk I/O, kept off the phone's thread.
        match spawn(start(config, link, settings, position, health)).await {
            Ok(started) => started,
            // The link was lent to the work that panicked, and went with it.
            Err(_) => {
                lent.lose();
                Err(StartError::LinkClosed)
            }
        }
    }

    /// The latest view, at once.
    #[must_use]
    pub fn view(&self) -> Viewed {
        self.views.borrow().clone()
    }

    /// The first view past `after` (0 for the first), or `None` once the capture has ended and
    /// no newer view exists.
    pub async fn next_view(&self, after: u64) -> Option<Viewed> {
        let mut views = self.views.clone();
        loop {
            {
                let view = views.borrow_and_update();
                if view.seq > after {
                    return Some(view.clone());
                }
            }
            // Fails only once the stream has ended and its last view is read.
            views.changed().await.ok()?;
        }
    }

    /// Whether the app shows the receiver's sky, which the bridge's receiver is asked for only
    /// while it is shown.
    pub fn show_sky(&self, visible: bool) {
        self.controls.show_sky(visible);
    }

    /// Start the scan without waiting for a GPS fix. Nothing once the wait is over.
    ///
    /// # Errors
    /// [`SteerError::Busy`] when the engine takes no command: its queue is full, or the capture
    /// has stopped.
    pub fn start_without_fix(&self) -> Result<(), SteerError> {
        Ok(self.controls.command(Command::StartWithoutFix)?)
    }

    /// Put the edit's moved rows in force and save them. The comparison is against the capture's
    /// latest snapshot.
    ///
    /// # Errors
    /// A value the app's types refuse, [`SteerError::ExcludedSsid`] for an excluded list the
    /// settings' rules refuse, or [`SteerError::Busy`] when the engine takes no command; then
    /// nothing is sent, switched or saved.
    pub fn apply(&self, edit: SettingsEdit) -> Result<Applied, SteerError> {
        let edit = edit.into_app()?;
        self.running()?;
        let snapshot = Arc::clone(&self.snapshots.borrow());
        Ok(self.controls.apply(&edit, &snapshot)?.into())
    }

    /// Put `ssids` in force as the excluded list, and save only them.
    ///
    /// # Errors
    /// [`SteerError::ExcludedSsid`] for a list the settings' rules refuse, and
    /// [`SteerError::Busy`] when the engine takes no command; then nothing is sent or saved.
    pub fn apply_excluded(&self, ssids: Vec<String>) -> Result<Saved, SteerError> {
        check_excluded(&ssids)?;
        self.running()?;
        Ok(self.controls.apply_excluded(&ssids)?.into())
    }

    /// Switch the node in `slot` (the view's `SlotShown::index`) off and on. The bridge's answer
    /// arrives in `View::answers`.
    ///
    /// # Errors
    /// [`SteerError::NoSuchSlot`] when `slot` names none, and [`SteerError::Busy`] when the
    /// engine takes no command.
    pub fn power_cycle(&self, slot: u8) -> Result<(), SteerError> {
        let slot = Slot::from_u8(slot).ok_or(SteerError::NoSuchSlot { slot })?;
        Ok(self.controls.command(Command::PowerCycle { slot })?)
    }

    /// Format the bridge's SD card. The bridge's answer arrives in `View::answers`.
    ///
    /// # Errors
    /// [`SteerError::Busy`] when the engine takes no command.
    pub fn format_sd(&self) -> Result<(), SteerError> {
        Ok(self.controls.command(Command::FormatSd)?)
    }

    /// Stop the capture, wait for its last rows to commit and its last view, and give the link
    /// back to its `Link`.
    ///
    /// # Errors
    /// [`StopError::AlreadyStopped`] on a second call, and [`StopError::Panicked`] when a capture
    /// task panicked.
    pub async fn stop(&self) -> Result<CaptureEnd, StopError> {
        let running = self.lock().take().ok_or(StopError::AlreadyStopped)?;
        let link = Arc::clone(&self.link);
        // On the runtime, so a phone that stops waiting still has the link given back.
        match spawn(stop(running, Arc::clone(&link))).await {
            Ok(ended) => ended,
            Err(_) => {
                link.lose();
                Err(StopError::Panicked)
            }
        }
    }
}

impl Session {
    /// [`SteerError::Busy`] once the capture has stopped, so nothing is saved for a capture
    /// that has ended.
    fn running(&self) -> Result<(), SteerError> {
        if self.lock().is_some() { Ok(()) } else { Err(SteerError::Busy) }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Running>> {
        // `take` is the only write, so a panic elsewhere leaves nothing torn.
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let running = self.running.get_mut().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(running) = running {
            let link = Arc::clone(&self.link);
            drop(spawn(async move {
                if let Err(error) = stop(running, link).await {
                    tracing::warn!(%error, "a capture let go of did not stop cleanly");
                }
            }));
        }
    }
}

/// [`Session::start`]'s work, on the library's runtime. The link is lent until the capture holds
/// it, and goes back, parked, when the store refuses it.
async fn start(
    config: CaptureConfig,
    link: Arc<Link>,
    settings: Arc<Settings>,
    position: PositionSources,
    health: Option<Arc<HealthFeed>>,
) -> Result<Arc<Session>, StartError> {
    let (handle, announced) = link.lend().await.map_err(|error| match error {
        LinkError::InUse => StartError::LinkInUse,
        _ => StartError::LinkClosed,
    })?;
    let simulated = link.is_simulated();
    let sources = Sources {
        named: None,
        bridge: position.bridge_receiver.then(|| Gps::bridged(DEFAULT_MAX_AGE)),
        platform: position.location.as_ref().map(|feed| feed.feed()),
        searched: None,
        fallback: None,
        fixed: position.fixed,
    };
    let settings = settings.app();
    let saved = settings.saved();
    let capture = SessionConfig {
        store: StoreConfig::new(&config.db_path),
        space: Box::new(DiskSpace::holding(Path::new(&config.db_path))),
        notes: config.notes,
        test_data: simulated || sources.is_test_data(),
        link: (!simulated).then_some(Over::Bluetooth.into()),
        position: sources.chain(DEFAULT_MAX_AGE),
        bluetooth: config.bluetooth,
        wait_for_fix: sources.waits_for_fix(saved.gps.waits_for_fix(), simulated),
        record_raw: config.record_raw,
        excluded_ssids: saved.excluded_ssids,
        gps_rate_hz: saved.gps.bridge_rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ),
        // The simulated bridge has no receiver to aid.
        gps_aid_dir: config.gps_aid_dir.filter(|_| !simulated).map(PathBuf::from),
        // A phone sets its clock from the network.
        clock_trusted: true,
        build: config.build,
    };
    let settings = if simulated { settings.simulated() } else { settings.over(Over::Bluetooth) };
    let health = health.map(|feed| feed.reader());
    let capture = match Capture::start(capture, handle, announced, health, settings) {
        Ok(capture) => capture,
        Err(Refused { reason, link: handle }) => {
            link.give_back(*handle);
            return Err(refused(reason));
        }
    };
    // The simulator stands in for a bridge on USB, as the terminal shows it.
    let over = if simulated { Over::Usb } else { Over::Bluetooth };
    let (views, viewing) = follow(&capture, over);
    let controls = capture.controls();
    let snapshots = capture.snapshots();
    let running = Mutex::new(Some(Running { capture, viewing }));
    Ok(Arc::new(Session { link, running, controls, snapshots, views }))
}

/// Why a capture did not start, as the phone is told it.
fn refused(reason: Refusal) -> StartError {
    match reason {
        Refusal::Store(StoreError::Exists(path)) => {
            StartError::Exists { path: path.display().to_string() }
        }
        Refusal::Store(error) => StartError::Store { detail: chain(&error) },
        Refusal::NoSpace { free } => StartError::NoSpace { free },
        Refusal::Incompatible(core) => StartError::Incompatible {
            bridge: core.version,
            host: BRIDGE_VERSION,
            standing: core.standing,
        },
    }
}

/// A capture under way, and the task numbering its views.
#[derive(Debug)]
struct Running {
    capture: Capture,
    viewing: JoinHandle<()>,
}

/// Stop the capture, wait for its last view, and give its link back to `link`, or close `link`
/// when a task panicked.
async fn stop(running: Running, link: Arc<Link>) -> Result<CaptureEnd, StopError> {
    match running.capture.stop().await {
        Ok(end) => {
            link.give_back(end.link);
            // The capture's snapshots have ended, so this task ends on the last of them.
            if let Err(error) = running.viewing.await {
                tracing::warn!(%error, "the view task panicked");
            }
            let StoreReport { written, dropped, failed, .. } = end.report;
            Ok(CaptureEnd { written, dropped, failed, reason: end.reason })
        }
        Err(_) => {
            link.lose();
            Err(StopError::Panicked)
        }
    }
}

/// The numbered views of `capture`'s snapshots over `over`, the first 1, until its snapshots end,
/// and the task that numbers them.
fn follow(capture: &Capture, over: Over) -> (watch::Receiver<Viewed>, JoinHandle<()>) {
    let mut snapshots = capture.snapshots();
    let first = View::of(&snapshots.borrow_and_update(), over);
    let (sender, views) = watch::channel(Viewed { seq: 1, view: first });
    let viewing = spawn(async move {
        let mut seq = 1;
        while snapshots.changed().await.is_ok() {
            seq += 1;
            let view = View::of(&snapshots.borrow_and_update(), over);
            // A session let go of reads no more.
            if sender.send(Viewed { seq, view }).is_err() {
                break;
            }
        }
    });
    (views, viewing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_error_carries_free_bytes_when_space_is_short() {
        let error = refused(Refusal::NoSpace { free: 96 << 20 });
        assert!(matches!(error, StartError::NoSpace { free: 100_663_296 }), "{error:?}");
    }
}
