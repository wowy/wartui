//! The app: one task that holds the link, the watch or the capture, runs [`flow`]'s effects and
//! publishes a model on every change. The only module that spawns.
//!
//! **The map's follower is a second task** beside it ([`map::follow`]), so a long read of a
//! capture's trail never holds up an intent. The task tells it what to follow on a channel that
//! keeps the latest, and it reports each read's outcome on the task's job channel. It publishes
//! the trail on a channel of its own, which [`App::next_trail`] reads, and ends when the task's
//! state drops, which ends the trail.
//!
//! **[`App::send`] returns at once.** An intent queues for the task, which takes them in order
//! against everything else it hears: the wait for the bridge, a snapshot, a stop's end. It refuses
//! only what it can judge without waiting: an app shut down.
//!
//! **Models publish on change, coalesced.** The task publishes after each thing it hears, only
//! when the model differs from the last, on a channel that keeps the newest alone. A slow reader
//! skips to it, and [`App::next_model`] never returns a number at or below the one it was given.
//!
//! **The last model is the shut-down one**: no bridge, nothing to keep alive, and no phone source
//! that could start a capture, so none wants the location. The task publishes
//! it after the capture stops and the link closes, then ends. [`App::next_model`] hands over a
//! model its reader has not seen before it returns `None`, so a phone sees the app stop.
//!
//! **The notice clears itself** 8 s after it was set, on tokio's clock, so a phone sends nothing to
//! dismiss it and a test with a paused clock reads it. Each notice said takes the next number, so a
//! phone that hid one still shows the same words said again within those 8 s.
//!
//! **The watch and the capture hand the link to each other**, through `Watch::stop` and
//! `Session::stop`. Neither closes it; [`Effect::Close`] and [`App::shutdown`] do.
//!
//! **A capture is named for the phone's local second.** `Start` carries the phone's offset from
//! UTC, the phone's word for which second it is, since `capture::dated_path` takes a local naive
//! time. The directory is created first, as `Store::create` makes no parents.
//!
//! **The phone's Wi-Fi, Bluetooth and cell towers each run with a capture started with its switch
//! on** ([`PhoneWifi`], [`PhoneBluetooth`], [`PhoneCell`]). `SetPhoneWifi`, `SetPhoneBluetooth` and
//! `SetPhoneCell` are the phone's choices, sent at start and on change, and hold from the next
//! capture's start: the running one keeps the sources it started with. `start_capture` is the only
//! place a source is added, so a capture started with every switch off is a fleet's alone, and a
//! watch runs none. Each is off here until the phone says, whatever the phone's saved choice
//! defaults to: the cell towers' defaults to on, and the phone sends it at start. Each start
//! installs a fresh feed, and every end of a capture clears it: the stop, the close, and a start
//! the session refused.
//!
//! **The phone's Bluetooth runs only in a capture started with Bluetooth**, since a capture's scan
//! type holds for the run. The session is then told that source has the run's Bluetooth, and the
//! nodes scan Wi-Fi alone until the capture ends (`docs/sources.md` § "Bluetooth"). One that is
//! refused or whose radio is off shows so in its line, and no node takes over. Its Wi-Fi and its
//! cell towers run in either scan type.
//!
//! **A capture with no device starts from `NoBridge`, over no link** (`flow`'s `//!`). Nothing is
//! held then but a survey, which is ended first, so what it heard connects nothing. Its rows are
//! placed by the phone's location alone, since there is no device to have a receiver, and its file
//! records that it had no device. `over` stays `None` for all of it, which is what every model
//! reads a capture with no device from, and is never read as the simulator, whose captures are test
//! data. Its last view goes as its stop ends: the summary holds what the capture came to, and
//! nothing runs that the view would show.
//!
//! **A capture's clock is trusted**: Android and iOS set their clocks from the network, so the
//! bridge's receiver may be given the time with its database. No database is kept between runs.
//!
//! **The Captures tab runs one job at a time**: a delete, a share or an upload. Each runs
//! on tokio's blocking pool and reports on the task's job channel, so the task keeps taking
//! intents. A job under way holds the slot, and an intent that would start another is refused
//! with a notice saying what runs. A job that ended stays until it is dismissed or another starts.
//! A delete runs inside the task, after its confirm: it is brief, and it orders against the
//! intents after it.
//!
//! **A capture's name is never joined into a path.** An intent names a capture by its file name,
//! which is matched against the rows last read, and the path is that row's. A name that matches no
//! row is ignored. An intent on every capture is refused until a read has listed them, so it never
//! takes an empty list for an empty directory.
//!
//! **The Captures cards are built when what they show changes**: the rows, the capture running,
//! the sites with keys or whether the excluded list is readable. The model is built after
//! everything the task hears, every snapshot included, and a card's dates are local-time
//! conversions.
//!
//! **Leftover upload directories go at start**, before the first intent is taken:
//! `upload::remove_leftovers` is safe only before this process's first upload, and the temporary
//! directory is the app's alone. The sweep takes this process's own pid as dead, so it assumes one
//! `App` per process over that directory: a second would delete a live upload's parts. The phone
//! app builds the core once, for the life of the process. The CSVs of shares over a day old go then
//! too, and before each CSV is built (`shares`).
//!
//! **The radio is wrapped once in the scan budget** (`scan_budget`), and the transport and the
//! survey both take the wrapped one, so every scan start counts against one budget.
//!
//! **A survey is held like a link**, with no link open: a task running `ble::survey` for
//! [`SURVEY_FOR`]. Opening a link, another survey and a close each end it first, aborting the task
//! and stopping its scan. What it heard fills the picker, keyed by octets: the radio's own key for
//! a peer stays in this module.
//!
//! **Where the platform has a device picker, a pick runs in place of every survey**
//! (`crate::picker`, [`Deps::picker`]), and is held as one: `searching` is true while it is on
//! screen, for as long as the operator takes. The device picked is the operator's own choice, so it
//! connects at once, for FIND DEVICES too. A picker closed with nothing picked sets no problem,
//! since it says so itself or the operator closed it. One that failed sets a failed survey's.
//!
//! **With a picker, `nearby` holds the devices already set up whenever none is connected.** The
//! OS's picker leaves those out, so the list is how the operator reaches one. The core asks the OS
//! for them as a pick closes, at a start whose launch connects nothing, each time the flow comes to
//! `NoBridge` with nothing held (`Core::list_set_up`), so the device last connected is the one
//! marked, and when the OS says they changed, as when the operator forgets one in the phone's
//! settings. All but the pick's run on the job channel and are no search: they hold nothing, connect
//! nothing, and leave `searching`, `searched` and the problem alone. A list that arrives once a
//! connect or a pick has begun is dropped, since a pick's own is newer. A change while a device is
//! connected, being connected or searched for lists nothing: the end of each lists them again.
//!
//! **With a picker, the operator's Connect picks the device again once its pairing is gone.** No
//! connect pairs there. So the core holds that device (`Core::unpaired`) from any cause that says
//! its pairing is gone: the device dropped it or refused this phone, the phone holds none, or
//! FORGET ALL PAIRINGS took it. It is held apart from the problem, which later causes replace: the
//! operator is told to power-cycle the device, and the reboot ends a try as a device not answering.
//! A `Connect` that names it is then a pick that offers it again, and so is one that names none
//! while it is the device remembered or none is. A `Connect` to another device opens a link. It is
//! held through a pick that failed or closed with nothing picked, until it is picked, a device
//! announces itself or a held link comes back up. A pick for it that failed names it, so TRY AGAIN
//! sends that `Connect`. The launch's own connect never opens the picker.
//!
//! **A held link that finds the pairing gone is not closed for it.** Another computer may have
//! cleared the pairings during a capture, and a capture is never stopped for that. With a picker
//! the device is held as unpaired while the link is down, the link line says to disconnect, and the
//! problem shows once the link closes: at the operator's Disconnect, after a capture's stop, or as
//! the transport ends.
//!
//! **The problem is the connect's, kept until replaced.** Each round of the wait for the device
//! ends at its first news (`link`'s `//!`) and sets it from that: a notice, or a failure. A round
//! that ends naming nothing sets it only when none is held, so a named cause is not lost to a
//! round that ran out while the transport waited to retry. Over Bluetooth it then says only that
//! the device is not answering: a silent round cannot tell a link still being opened from a device
//! that is connected and silent. A connect that does not reach the device, and a scan that does not
//! hear it, set that same problem to a word: the operator does the same for each, and a box that
//! changes at every retry reads as new trouble. A survey sets it from how it failed, or when it
//! heard no device, whether or not it was to connect one. One whose scan wanted location sets that
//! problem though the picker is filled with the devices the phone lists: the list alone would read
//! as a search that worked, and since nothing heard those devices, a survey to connect connects
//! none of them. `FindBridges`, `Connect`, `ConnectUsb`, the launch's connect and the device's
//! announcement clear it.
//!
//! **Until the device first answers, only the problem names a failure.** The header's link line says
//! the app is connecting, or the wait's last notice, whatever failure the transport retries. No link
//! was up to go down, and a second wording of one failure on every tab reads as a second failure.
//! Once a view arrives, the link line says why a link is down.
//!
//! **A phone that forgot the device is told so on the no-device screen.** The transport ends,
//! rather than pair, when a try it started by itself finds this phone holds no pairing
//! (`wartui_bridge::ble`, § "Only the operator's Connect pairs"). In the wait for the device that
//! is a failure that ends the wait at once. Under a watch or a capture the last view's link fault
//! names it, read as the held thing ends and before the flow closes the link, which clears the
//! view. Either sets the problem, whose TRY AGAIN is the operator's Connect and may pair, or picks
//! the device again, though the device takes a new pairing only inside its pairing window, which
//! its detail says. Neither closing the link nor a capture's stop touches it.
//!
//! **A pairing request the operator did not accept ends the wait too**, declined or unanswered,
//! since a retry would raise it again. TRY AGAIN is the operator's Connect, which does. A watch or
//! a capture never meets it: its link has answered, and its reconnects may not pair.
//!
//! **FORGET ALL PAIRINGS is heard to its end on the link it was sent over, from a status newer than
//! the send** (`device::Forgetting`). A status is newer when the device's uptime in it passes the
//! one read before the send, so a snapshot taken before the clear says nothing of it.
//!
//! - Over Bluetooth the link closes only on evidence that the device dropped this phone's pairing:
//!   a drop after a newer status read none, or a reconnect that met the phone's stale pairing
//!   (`LinkFaultKind::StaleBond`). A drop alone may be range, with the clear never landed, and
//!   closing on it would send the operator to forget a device that still keeps every pairing, with
//!   its window closed. So such a drop is the transport's to reconnect, and a link that comes back
//!   keeps listening. On evidence the problem is set before the flow closes the link
//!   (`flow`'s `//!`): forget the device in Bluetooth settings, then pair again, or on iOS pick it
//!   again.
//! - Over USB or the simulator the link stays. The first newer status that reads no pairing says
//!   every pairing went. One that reads a pairing left is believed only from the second, since
//!   the first may answer a poll the device ran before the clear.
//! - Over USB, every pairing gone also forgets the device's Bluetooth address, which is what makes
//!   the launch connect: this phone's pairing went with the rest, and that connect may not pair.
//!   The watch saves it, over USB as the link used last, so no launch connects until this phone
//!   reaches the device over Bluetooth again. The device itself stays remembered. The simulator's
//!   device is not the one remembered, so it forgets nothing here.
//!
//! A close, an open or a stage that leaves `Idle` and `Summary` stops listening.
//!
//! **`ConnectUsb` lists the phone's ports before it changes anything.** The model carries no "a
//! device is plugged in": whether one is, and whether the operator granted it, is the phone's to
//! know and show. So with no port offered the notice says so, and the stage, a survey and a link
//! being opened stay as they are.
//!
//! **A device reached over Bluetooth before connects at launch.** With a radio, the task feeds the
//! flow its launch before it takes anything else, when either holds:
//!
//! - A Bluetooth address is remembered, whichever link was used last. Only a Bluetooth connection
//!   sets it (`wartui_bridge::remember`), and forgetting every pairing over USB clears it.
//! - A device is remembered with no Bluetooth address, and `[device] link` is saved as
//!   `bluetooth`. Turning `remember device` off and on over Bluetooth leaves that: off forgets the
//!   device, and on remembers the one connected by its own address alone. The transport scans for
//!   it.
//!
//! So a device reached only over USB, which this phone may hold no pairing with, starts no connect.
//! The launch connects as `Connect` does, except that the phone may not pair: the operator asked
//! for nothing (`flow`'s `//!`). The core does not know at launch whether a cable is in, and need
//! not: a `ConnectUsb` replaces a link being opened. The watch saves the link and the device once
//! one announces itself, as `run` does.
//!
//! **The Settings tab's form follows the device after every step**, before each publish, and is
//! seeded again whatever is staged when the device's first view arrives or the link closes. A live
//! Apply holds the form it applied until the device's reports show it (`settings`'s `//!`). The
//! device's answer to a format shows once, by its id, as a power-cycle's does.
//!
//! **An update is held like the watch, and owns the link while it runs** (`crate::update`). Its
//! download runs on the blocking pool first, while the watch still holds the link, so a failed or
//! stopped download leaves the watch running and sends nothing. Only a download that succeeded
//! stops the watch and hands its link to the update task. While the download runs, the watch
//! keeps the link but takes no command: the Settings tab shows the device locked, and a setting
//! or a format sent then would be cut off when the update takes the link. A download's report
//! carries its number, and one stopped or overtaken by a close is dropped. The task gives the link
//! back when it ends, and a watch starts on it. A stop asks the task to stop, which leaves every
//! node with a firmware that runs. Once the device installs its new firmware STOP is refused with
//! the progress's lock until the nodes step starts, and a close then waits for the task: the
//! device's update runs to its outcome, and the close drops the stop's sender, which ends the
//! nodes step at once. How the update ended stays on the Device tab until it is dismissed or the
//! next UPDATE starts.
//!
//! **An incompatible device's problem offers UPDATE** (`Core::offer`). `ready` keeps the core the
//! device announced, with how its link was opened, and an UPDATE at `NoBridge` downloads with no
//! link held. The update's link is then opened again (`link::reopen`), held to that device. An
//! update that leaves it incompatible, or ends before it reaches it, returns to `NoBridge` with
//! the problem the device's `Ready` gives; one that brings it to this app's firmware watches it.
//!
//! **The map's WDGWars territories are one more job on the job channel**, one at a time, run by
//! `map::territory`'s `Overlay`, which says when to ask and holds no key. The task holds the key
//! and builds the request's client for each job. Each job plans and fetches on the blocking pool,
//! so the task keeps taking intents. It says when it starts fetching, so a plan that finds nothing
//! due, once a minute, never reads as a fetch. The task wakes when the overlay's next plan is due.
//! `territories.db` lives in [`Dirs::data`]: it is not a capture, so it stays out of the captures'
//! directory, and the phone's cache directory may be emptied under an open connection. Neither the
//! camera nor a region reaches a log: every intent is logged at `debug`, and `MapCamera`'s `Debug`
//! prints the zoom alone, as `MapPoint`'s prints no coordinate.
//!
//! **SAVE FOR OFFLINE shares the territory slot** with a view's jobs: a keep waits for a view's
//! fetch to end, and the view's plan waits for the keep. Its job plans the circle around `here`
//! once and fetches its regions in turn on the blocking pool, saying how many it plans and when
//! each commits, so the progress and the revision move with each commit. Each fetch passes the
//! whole circle to the trim as `keep`, so a later region never evicts an earlier one. The center
//! never reaches a log: the job logs region, tile and cell counts, and its ask has no `Debug`.
//! What the cache holds is read once at start and again as each job ends, so the model words it
//! before any fetch.
//!
//! **A tapped cell is read on the job channel too**, on the blocking pool, and each commit the
//! task hears reads the selected cell again. The overlay numbers each read, so only the latest
//! applies, and one tagged with an older revision is read again.
//!
//! **What is stored in view is read there too while no view's job may start**, during a hold or
//! with the map hidden. The task asks the overlay for that read after each event, before it
//! publishes.
//!
//! **[`App::territory_tile`] reads outside the task**, on the thread that calls it, with its own
//! read-only connection, so neither a fetch nor the task's queue holds it up, and a map's worker
//! threads read several tiles at once. It takes only the overlay's state, on or off, from the last
//! model. A tile is not tagged with the revision: the model carries that, and the map asks again
//! for its tiles when it moves.
//!
//! **Counts move each second without a report.** The device reports its pairing window every few
//! seconds; the task anchors each report and counts it down, and wakes at each whole second while
//! the window is open or a scan start would be held, publishing only on change.

use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use jiff::tz::Offset;
use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::{JoinError, JoinHandle};
use tokio::time::Instant;
use wartui_app::capture::{self, CaptureRow, Exports};
use wartui_app::ops::{NotReady, ReadyNotice, ReadyWaited};
use wartui_app::position::Sources;
use wartui_app::session::{
    Controls, HostBuild, Panicked, Refusal as SessionRefusal, Refused, Session, SessionConfig,
    SessionEnd,
};
use wartui_app::settings::form::{Form, Row};
use wartui_app::settings::{ApiKeys, Link, Settings};
use wartui_app::territory::Client;
use wartui_app::update::offer::{self, Offer};
use wartui_app::update::release::Releases;
use wartui_app::upload::batch::{self, Batch, PrepareJob, Reported, SendJob};
use wartui_app::upload::{self, Endpoints};
use wartui_app::view::{Fault, LinkFault, LinkFaultKind, PairingShown, View};
use wartui_app::watch::Watch;
use wartui_bridge::ble::{self, Survey};
use wartui_bridge::pipe::{Ports, Radio, RadioError, Sighting};
use wartui_bridge::reasons;
use wartui_bridge::{BridgeCore, BridgeInfo, DisconnectCause, LinkHandle};
use wartui_core::engine::{Command, Snapshot};
use wartui_core::feed::FixFeed;
use wartui_core::gps::Gps;
use wartui_core::health::{Health, HealthReader};
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::record::{HostLink, SourceId};
use wartui_core::source::SightingFeed;
use wartui_core::space::FreeSpace;
use wartui_core::store::{self, StoreConfig, UploadSite};
use wartui_core::territory::Held as TerritoryHeld;
use wartui_core::ubx;
use wartui_proto::bus::Slot;
use wartui_proto::link::BRIDGE_VERSION;
use wartui_proto::mac;

use crate::captures::{
    self, CaptureCard, CapturesIntent, CapturesModel, DeleteWhat, JobModel, ShareTo, ShareWhat,
    UploadWhich,
};
use crate::device::{
    self, Cause, ConnectModel, DeviceIntent, Forgetting, Forgot, Remedy, Seen, UpdateOutcome,
    UpdateRunning, UpdateShown,
};
use crate::flow::{self, At, Effect, Event, LinkAfter, Refusal, Rig, Stage};
use crate::host::Host;
use crate::intent::Intent;
use crate::link::{self, Simulator};
use crate::map::streets::StreetsKeep;
use crate::map::territory::{self, Look, Overlay, Pick, ViewSummary};
use crate::map::{self, Follow, MapIntent, Outcome, TerritoryState, Trail, TrailDelta};
use crate::model::{AppModel, LinkModel, LinkOver, Notice, Numbered, TextLine, Tone, Wants};
use crate::picker::DevicePicker;
use crate::scan::{self, PhoneRadio, PhoneRadios, ScanIntent, SummaryModel};
use crate::scan_budget::Budgeted;
use crate::settings::{self, Applying, ListEdit, Put, SettingsIntent, Tab};
use crate::shares;
use crate::source::{PHONE_BLUETOOTH, PhoneBluetooth, PhoneCell, PhoneWifi};
use crate::update::{self, DownloadError, Images, Pin, Reached, Updated};
use crate::wording;
use crate::wording::captures as words;
use crate::wording::settings as settings_words;
use crate::wording::update as update_words;

/// How long a notice stays.
const NOTICE_FOR: Duration = Duration::from_secs(8);

/// The WDGWars territory cache's file name, in [`Dirs::data`].
const TERRITORIES_FILE: &str = "territories.db";

/// How long a survey listens for the devices nearby.
const SURVEY_FOR: Duration = Duration::from_secs(4);

/// One `.db`, its WAL folded in.
const MIME_DATABASE: &str = "application/vnd.sqlite3";
/// A `.db` and its `-wal`, together.
const MIME_DATABASE_AND_WAL: &str = "application/octet-stream";
/// A CSV's gzipped parts.
const MIME_EXPORT: &str = "application/gzip";

/// What runs on the blocking thread before an upload's prepare.
type Hook = Arc<dyn Fn() + Send + Sync>;

/// A test's seams into [`App`]. No shipped build sets them.
#[cfg(feature = "testing")]
#[derive(Default)]
pub struct Seams {
    /// What `Simulate { nodes }` opens, or the simulator a shipped app opens when `None`.
    pub simulator: Option<Simulator>,
    /// Runs on the blocking thread before each upload's prepare, so a test can hold one.
    pub before_prepare: Option<Hook>,
}

/// Makes the reader of the free space on the storage a capture goes on, from the capture's path.
pub type SpaceOf = Arc<dyn Fn(&Path) -> Box<dyn FreeSpace> + Send + Sync>;

/// What the app is given by the phone.
pub struct Deps {
    /// The phone's Bluetooth, or `None` where the app has none.
    pub radio: Option<Arc<dyn Radio>>,
    /// The platform's own device picker, which `radio`'s survey gives way to, or `None` where the
    /// app finds devices by surveying.
    pub picker: Option<Arc<dyn DevicePicker>>,
    /// The phone's USB port: the device offered on it, or nothing. `None` where the app has none.
    pub ports: Option<Arc<dyn Ports>>,
    /// The saved settings, and the path that saves them.
    pub settings: Settings,
    /// The phone's location feed, or `None` where it has none.
    pub location: Option<FixFeed>,
    /// The phone's Wi-Fi scanner, or `None` where it has none.
    pub wifi: Option<PhoneWifi>,
    /// The phone's Bluetooth scanner, or `None` where it has none.
    pub bluetooth: Option<PhoneBluetooth>,
    /// The phone's cellular radio, or `None` where it has none.
    pub cell: Option<PhoneCell>,
    /// The phone's own battery and temperature, read once per host sample; `None` records nothing.
    pub health: Option<Arc<dyn Fn() -> Health + Send + Sync>>,
    /// The free space each capture stops itself by: `wartui_app::disk::DiskSpace` in a shipped app.
    pub space: SpaceOf,
    /// Where the app keeps its files.
    pub dirs: Dirs,
    /// The build a capture records as its provenance.
    pub build: HostBuild,
    /// The phone or tablet the app runs on, which its lines name.
    pub host: Host,
    /// Where each upload site is reached: `Endpoints::live()` in a shipped app.
    pub endpoints: Endpoints,
    /// Where UPDATE fetches a release's images: `Releases::live()` in a shipped app.
    pub releases: Releases,
}

/// Where the app keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Every capture.
    pub captures: PathBuf,
    /// Files the app removes when it is done with them.
    pub temp: PathBuf,
    /// Files the app keeps that are not captures: `territories.db`, the WDGWars territory cache,
    /// and the release images an update downloads, under `firmware/`.
    pub data: PathBuf,
}

/// Why [`App::send`] took no intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// The app has shut down.
    ShutDown,
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShutDown => f.write_str("the app has shut down"),
        }
    }
}

impl std::error::Error for Rejected {}

/// The running app.
#[derive(Debug)]
pub struct App {
    inbox: mpsc::UnboundedSender<Message>,
    models: watch::Receiver<Numbered<AppModel>>,
    trails: watch::Receiver<Trail>,
    shut: AtomicBool,
    task: Mutex<Option<JoinHandle<()>>>,
    follower: Mutex<Option<JoinHandle<()>>>,
    /// The territory cache, which [`Self::territory_tile`] reads.
    territories: PathBuf,
}

/// What the task is sent.
#[derive(Debug)]
enum Message {
    Intent(Intent),
    Shutdown,
}

impl App {
    /// Start the app's task. Call it inside a tokio runtime.
    #[must_use]
    pub fn start(deps: Deps) -> Self {
        Self::starting(deps, link::simulator(), None)
    }

    /// [`Self::start`], with `Simulate { nodes }` opening what `simulator` returns rather than a
    /// `SimTransport` of its own. A test's seam: it can hold the link's other end.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn start_with_simulator(
        deps: Deps,
        simulator: impl Fn(u8) -> Result<LinkHandle, wartui_bridge::TransportError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::start_with_seams(
            deps,
            Seams { simulator: Some(Arc::new(simulator)), ..Seams::default() },
        )
    }

    /// [`Self::start`], through a test's [`Seams`].
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn start_with_seams(deps: Deps, seams: Seams) -> Self {
        let Seams { simulator, before_prepare } = seams;
        Self::starting(deps, simulator.unwrap_or_else(link::simulator), before_prepare)
    }

    fn starting(deps: Deps, simulator: Simulator, before_prepare: Option<Hook>) -> Self {
        let (follow, asked) = watch::channel(Follow::first());
        let (trail, trails) = watch::channel(Trail::empty(map::FIRST_EPOCH, 0));
        let territories = deps.dirs.data.join(TERRITORIES_FILE);
        let (core, done) = Core::new(deps, simulator, before_prepare, follow);
        let first = core.model();
        let (publish, models) = watch::channel(Numbered { seq: 1, value: first.clone() });
        let (inbox, received) = mpsc::unbounded_channel();
        let jobs = core.jobs.clone();
        let follower = tokio::spawn(map::follow(asked, trail, move |report| {
            let _ = jobs.send(Done::Trail(report));
        }));
        let task = tokio::spawn(run(core, received, done, publish, first));
        Self {
            inbox,
            models,
            trails,
            shut: AtomicBool::new(false),
            task: Mutex::new(Some(task)),
            follower: Mutex::new(Some(follower)),
            territories,
        }
    }

    /// Queue `intent`, and return at once.
    ///
    /// # Errors
    /// [`Rejected::ShutDown`] once [`Self::shutdown`] has been called.
    pub fn send(&self, intent: Intent) -> Result<(), Rejected> {
        if self.shut.load(Ordering::Relaxed) {
            return Err(Rejected::ShutDown);
        }
        self.inbox.send(Message::Intent(intent)).map_err(|_| Rejected::ShutDown)
    }

    /// The latest model.
    #[must_use]
    pub fn model(&self) -> Numbered<AppModel> {
        self.models.borrow().clone()
    }

    /// The newest model numbered past `after`, once there is one, or `None` once the app has shut
    /// down with none past `after`. The last model, the shut-down one, is handed over first.
    pub async fn next_model(&self, after: u64) -> Option<Numbered<AppModel>> {
        let mut models = self.models.clone();
        loop {
            {
                let model = models.borrow_and_update();
                if model.seq > after {
                    return Some(model.clone());
                }
            }
            // Closed with nothing newer: the app has shut down.
            models.changed().await.ok()?;
        }
    }

    /// What changed in the Map tab's trail since the caller's last delta. `epoch`, `after_seq` and
    /// `rev` are what the caller holds from it: its `epoch` and `rev`, and the last closed `seq` it
    /// now holds; 0, 0 and 0 at first.
    ///
    /// Another epoch resolves at once with a reset and the whole trail. The current one waits
    /// until the trail's `rev` differs from `rev`, then gives the closed segments past `after_seq`
    /// and the open one. A call that is waiting resolves, with a reset, when the epoch moves.
    /// `None` once the app has shut down.
    pub async fn next_trail(&self, epoch: u32, after_seq: u32, rev: u64) -> Option<TrailDelta> {
        let mut trails = self.trails.clone();
        loop {
            // Closed: the follower has ended, and the app with it.
            trails.has_changed().ok()?;
            if let Some(delta) = trails.borrow_and_update().owed(epoch, after_seq, rev) {
                return Some(delta);
            }
            trails.changed().await.ok()?;
        }
    }

    /// The WDGWars territory overlay's web-mercator tile `z`/`x`/`y`, as a Mapbox Vector Tile with
    /// the layers [`CELLS_LAYER`](map::CELLS_LAYER) and [`GRID_LAYER`](map::GRID_LAYER).
    ///
    /// It blocks on the read, and needs no tokio context: call it on a map's own worker threads,
    /// several at once, and never on a thread that draws or on the runtime's.
    ///
    /// Empty when there is nothing to draw there: the last model shows the overlay off, `z` is
    /// below [`DRAW_ZOOM`](map::DRAW_ZOOM) or past [`TILE_MAX_ZOOM`](map::TILE_MAX_ZOOM), the
    /// address is off the zoom's range, or nothing is stored there. `None` when the read failed:
    /// call it once more, then answer the map with an error. MapLibre does not ask again for a tile
    /// that failed while it stays in view.
    #[must_use]
    pub fn territory_tile(&self, z: u8, x: u32, y: u32) -> Option<Vec<u8>> {
        if self.models.borrow().value.map.territory.state == TerritoryState::Off {
            return Some(Vec::new());
        }
        territory::tile::read(&self.territories, z, x, y)
    }

    /// Stop a capture, committing its last batch, close the link, publish the shut-down model and
    /// end the models and the trail.
    pub async fn shutdown(&self) {
        self.shut.store(true, Ordering::Relaxed);
        let _ = self.inbox.send(Message::Shutdown);
        let task = self.task.lock().await.take();
        match task {
            Some(task) => {
                if let Err(error) = task.await {
                    tracing::error!(%error, "the app's task panicked");
                }
            }
            // Another caller is waiting on the task: wait for the models to end.
            None => {
                let mut models = self.models.clone();
                while models.changed().await.is_ok() {}
            }
        }
        // The task's state has dropped, so the follower ends.
        let follower = self.follower.lock().await.take();
        match follower {
            Some(follower) => {
                if let Err(error) = follower.await {
                    tracing::error!(%error, "the map's follower panicked");
                }
            }
            None => {
                let mut trails = self.trails.clone();
                while trails.changed().await.is_ok() {}
            }
        }
    }
}

/// The task: take what it hears, one thing at a time, and publish the model when it changed.
/// Last, the shut-down model; the channel closes as the task ends.
async fn run(
    mut core: Core,
    mut inbox: mpsc::UnboundedReceiver<Message>,
    mut done: mpsc::UnboundedReceiver<Done>,
    publish: watch::Sender<Numbered<AppModel>>,
    first: AppModel,
) {
    let mut last = first;
    let mut seq = 1;
    core.remove_leftovers().await;
    core.refresh();
    core.read_stored();
    core.launch().await;
    core.follow_form();
    publish_changed(&publish, &mut seq, &mut last, core.model());
    loop {
        let tick = core.next_tick();
        tokio::select! {
            message = inbox.recv() => match message {
                Some(Message::Intent(intent)) => core.intent(intent).await,
                Some(Message::Shutdown) | None => break,
            },
            heard = heard(&mut core.held, core.over) => core.heard(heard).await,
            // The core holds a sender, so the channel never closes.
            Some(job) = done.recv() => core.done(job).await,
            () = expiry(core.notice_until) => {
                core.notice = None;
                core.notice_until = None;
            }
            // Only the counts moved: the model is rebuilt below.
            () = expiry(tick) => {}
            () = expiry(core.overlay.wake_at()) => core.territory_due(),
            () = started(core.scans.as_deref()) => {}
            () = devices_changed(core.picker.as_deref()) => core.list_set_up(),
        }
        core.locate_keep();
        core.look_at_view();
        core.follow_form();
        publish_changed(&publish, &mut seq, &mut last, core.model());
    }
    core.shut_down(&mut done).await;
    core.follow_form();
    publish_changed(&publish, &mut seq, &mut last, core.model());
    tracing::info!("the app shut down");
}

/// Publish `model` as the next number, when it differs from `last`.
fn publish_changed(
    publish: &watch::Sender<Numbered<AppModel>>,
    seq: &mut u64,
    last: &mut AppModel,
    model: AppModel,
) {
    if model != *last {
        *seq += 1;
        publish.send_replace(Numbered { seq: *seq, value: model.clone() });
        *last = model;
    }
}

/// Resolves after the next scan start `scans` makes, or never with no radio.
async fn started(scans: Option<&Budgeted>) {
    match scans {
        Some(scans) => scans.started().await,
        None => std::future::pending().await,
    }
}

/// Resolves once the OS adds or removes a device set up with the app, or never with no picker.
async fn devices_changed(picker: Option<&dyn DevicePicker>) {
    match picker {
        Some(picker) => picker.changed().await,
        None => std::future::pending().await,
    }
}

/// Resolves at `until`, or never.
async fn expiry(until: Option<Instant>) {
    match until {
        Some(until) => tokio::time::sleep_until(until).await,
        None => std::future::pending().await,
    }
}

/// What the app holds.
#[derive(Debug, Default)]
enum Held {
    /// Nothing open.
    #[default]
    Nothing,
    /// A survey or a pick, with no link open. `connect_one`: connect the only device a survey
    /// hears.
    Surveying { task: JoinHandle<Searched>, connect_one: bool },
    /// A link, waiting for the bridge, and the wait's notices as they come.
    Opening { link: LinkHandle, notices: Vec<ReadyNotice> },
    /// A link between a watch and a capture, with the bridge it still had announced.
    Linked { link: LinkHandle, bridge: Option<BridgeInfo> },
    /// A watch, and its snapshots.
    Watching { watch: Watch, snapshots: watch::Receiver<Arc<Snapshot>> },
    /// A capture, and its snapshots.
    Capturing { session: Session, snapshots: watch::Receiver<Arc<Snapshot>> },
    /// A capture stopping.
    Stopping { stop: JoinHandle<Result<SessionEnd, Panicked>> },
    /// An update's task, which holds the link, and what it reports as it goes.
    Updating { task: JoinHandle<Updated>, progress: watch::Receiver<UpdateRunning> },
}

/// What a search for a device came to.
#[derive(Debug)]
enum Searched {
    /// A survey ended.
    Surveyed(Result<Survey, RadioError>),
    /// The platform's picker closed, with every device the OS lists as paired, `picked` included.
    /// `again` ends the device it was to offer again.
    Picked {
        again: Option<[u8; 2]>,
        picked: Result<Option<Sighting>, RadioError>,
        listed: Vec<Sighting>,
    },
}

/// Pick a device in `picker`, with the device ending in `again` offered again, and list through
/// `radio` those the OS holds paired.
async fn pick(
    picker: Arc<dyn DevicePicker>,
    radio: Arc<dyn Radio>,
    again: Option<[u8; 2]>,
) -> Searched {
    let picked = picker.pick(again).await;
    let heard = picked.iter().flatten().cloned().collect();
    let listed = ble::beside_listed(&*radio, heard).await;
    Searched::Picked { again, picked, listed }
}

/// Whether `fault` says the link is down because the device holds no pairing with this phone.
const fn says_unpaired(fault: &Fault) -> bool {
    matches!(
        fault,
        Fault::LinkDown(LinkFault {
            kind: LinkFaultKind::StaleBond | LinkFaultKind::NotBonded,
            ..
        })
    )
}

/// What the held thing said.
#[derive(Debug)]
enum Heard {
    /// A round of the wait for the bridge ended.
    Ready(ReadyWaited),
    /// A new snapshot, or `false` when the watch or capture ended.
    Snapshot(bool),
    /// The stop ended. Boxed: what a stop gives back is large.
    Stopped(Box<Result<Result<SessionEnd, Panicked>, JoinError>>),
    /// The survey or the pick ended.
    Surveyed(Result<Searched, JoinError>),
    /// The update reported progress.
    UpdateProgress,
    /// The update's task ended. Boxed: what it gives back is large.
    Updated(Box<Result<Updated, JoinError>>),
}

/// The next thing `held` says, or never while it says nothing.
async fn heard(held: &mut Held, over: Option<LinkOver>) -> Heard {
    match held {
        Held::Opening { link, notices } => {
            let over = over.unwrap_or(LinkOver::Simulated);
            Heard::Ready(link::ready_round(link, over, notices).await)
        }
        Held::Watching { snapshots, .. } | Held::Capturing { snapshots, .. } => {
            Heard::Snapshot(snapshots.changed().await.is_ok())
        }
        Held::Stopping { stop } => Heard::Stopped(Box::new(stop.await)),
        Held::Surveying { task, .. } => Heard::Surveyed(task.await),
        Held::Updating { task, progress } => tokio::select! {
            biased;
            ended = task => Heard::Updated(Box::new(ended)),
            Ok(()) = progress.changed() => Heard::UpdateProgress,
        },
        Held::Nothing | Held::Linked { .. } => std::future::pending().await,
    }
}

/// What a Captures job or the map's follower reports, on the task's job channel.
enum Done {
    /// The map's follower read a trail.
    Trail(map::Report),
    /// A read of the captures directory ended. Only the read numbered `seq`, the latest, counts.
    Rows { seq: u64, rows: Result<io::Result<Vec<CaptureRow>>, Unwound> },
    /// An upload's job reported.
    Upload(batch::Report),
    /// A share's files are ready, or not.
    Shared { capture: String, to: ShareTo, result: Result<Result<Shared, TextLine>, Unwound> },
    /// An update's download ended. Only the download numbered `seq`, the latest, counts.
    Downloaded { seq: u64, result: Result<Images, DownloadError> },
    /// The territory job planned a region and is fetching it.
    TerritoryFetching,
    /// The territory job ended.
    Territory(Result<territory::Report, Unwound>),
    /// The keep planned this many requests.
    KeepPlanned(u32),
    /// The keep committed a region.
    KeepCommitted,
    /// The keep ended.
    Keep(Result<territory::KeepReport, Unwound>),
    /// The start's read of what the territory cache holds ended: `None` when it could not be read.
    TerritoryStored(Option<territory::Stored>),
    /// The OS listed the devices set up, for [`Core::list_set_up`].
    SetUp(Vec<Sighting>),
    /// A tapped cell's read ended.
    Picked(Pick, Result<Option<TerritoryHeld>, Unwound>),
    /// A read of what is stored in view ended.
    Looked(Look, Result<ViewSummary, Unwound>),
}

/// A job panicked before it reported.
struct Unwound;

/// The files a share carries.
struct Shared {
    paths: Vec<PathBuf>,
    mime: &'static str,
    /// The WAL could not be folded in, so the `-wal` goes with the `.db`.
    unfolded: bool,
}

/// The Captures tab's job, as the task holds it.
enum Job {
    /// A share under way, or a job ended, as it reads.
    Shown(JobModel),
    /// A delete waiting for its answer, and what it takes.
    Deleting { ticket: u64, line: TextLine, captures: Vec<PathBuf> },
    /// An upload: the batch's stage.
    Upload,
}

/// The task's state.
struct Core {
    /// The phone's radio, held to the scan budget.
    radio: Option<Arc<dyn Radio>>,
    /// The same radio, for what the budget holds.
    scans: Option<Arc<Budgeted>>,
    /// The platform's device picker, run in place of a survey.
    picker: Option<Arc<dyn DevicePicker>>,
    /// The phone's USB port.
    ports: Option<Arc<dyn Ports>>,
    settings: Settings,
    location: Option<FixFeed>,
    /// The phone's Wi-Fi scanner, a source of the captures started with `phone_wifi` on.
    wifi: Option<PhoneWifi>,
    /// The phone's switch for its Wi-Fi as a source, off until the phone says.
    phone_wifi: bool,
    /// The phone's Bluetooth scanner, a source of the captures started with Bluetooth and
    /// `phone_bluetooth` on.
    bluetooth: Option<PhoneBluetooth>,
    /// The phone's switch for its Bluetooth as a source, off until the phone says.
    phone_bluetooth: bool,
    /// The phone's cellular radio, a source of the captures started with `phone_cell` on.
    cell: Option<PhoneCell>,
    /// The phone's switch for its cell towers as a source, off until the phone says. Its saved
    /// choice defaults to on, and is sent at start.
    phone_cell: bool,
    health: Option<Arc<dyn Fn() -> Health + Send + Sync>>,
    space: SpaceOf,
    captures: PathBuf,
    build: HostBuild,
    /// The phone or tablet the app runs on, which its lines name.
    host: Host,
    simulator: Simulator,
    at: At,
    held: Held,
    /// What reaches the bridge, while a link is open. `None` for all of a capture with no device.
    over: Option<LinkOver>,
    /// The watch's or the capture's latest view.
    view: Option<View>,
    /// The wait's last notice, for the link line until a view arrives or the try it came from
    /// fails. Never a failure, which is the problem's to say.
    waiting: Option<TextLine>,
    /// The bridge the wait heard announce itself, for the first watch.
    announced: Option<BridgeInfo>,
    /// Finding and connecting a device, for the Device tab. `searching`, `retry_in_s` and
    /// `find_hint` are filled as the model is built.
    connect: ConnectModel,
    /// The last two octets of the device whose pairing is gone, held only with a picker: the
    /// operator's Connect picks it again (the module's `//!`).
    unpaired: Option<[u8; 2]>,
    /// The key of the device the link being opened is for, if known.
    connecting_to: Option<String>,
    /// The pairing window the device last reported, and when.
    pairing_anchor: Option<(PairingShown, Instant)>,
    /// FORGET ALL PAIRINGS was sent over this link, and its end not yet heard (the module's
    /// `//!`).
    forgetting: Option<Forgetting>,
    /// Whether the receiver's sky is on screen.
    sky: bool,
    /// The capture running, or the last one.
    capture: Option<PathBuf>,
    /// The last capture stopped, for `Summary`.
    summary: Option<SummaryModel>,
    notice: Option<Notice>,
    notice_until: Option<Instant>,
    /// The last notice's number, 0 before the first.
    notices: u64,
    /// Where an upload's parts and a share's CSV are built.
    temp: PathBuf,
    /// The version a share's and an upload's CSV names: the build's, else this crate's.
    version: String,
    /// The upload under way, or how the last ended.
    batch: Batch,
    /// Where each Captures job reports.
    jobs: mpsc::UnboundedSender<Done>,
    /// Runs before each upload's prepare: a test's seam, `None` in a shipped app.
    before_prepare: Option<Hook>,
    /// The captures last read, newest first.
    rows: Vec<CaptureRow>,
    /// A read of the captures directory has ended.
    loaded: bool,
    /// Why the last read failed.
    rows_error: Option<TextLine>,
    /// The number of the latest read asked for.
    rows_seq: u64,
    /// The sites with keys, as last read from the saved settings.
    involved: Vec<UploadSite>,
    /// A card per row, rebuilt by [`Self::rebuild_cards`] when the rows, the capture running or
    /// `involved` change. Anything that saves the keys, such as the Settings tab's key save,
    /// calls [`Self::note_keys`] so the cards follow.
    cards: Vec<CaptureCard>,
    /// The Captures tab's job.
    job: Option<Job>,
    /// How many captures the upload's request named.
    upload_captures: u32,
    /// The last delete, share or format ticket given.
    ticket: u64,
    /// The Settings tab.
    tab: Tab,
    /// Whether the form was last seeded from the device's view, so [`Self::follow_form`] sees it
    /// arrive and go.
    form_live: bool,
    /// The Map tab.
    map: MapShown,
    /// The map's WDGWars territory overlay.
    overlay: Overlay,
    /// Keeping the map's streets for offline use.
    streets: StreetsKeep,
    /// The saved WDGWars key, trimmed, for the territory requests. `Core` has no `Debug`.
    wdgwars_key: String,
    /// Where WDGWars is reached: its territory endpoint is on the upload's site.
    wdgwars: String,
    /// The territory cache.
    territories: PathBuf,
    /// Where UPDATE fetches a release's images.
    releases: Releases,
    /// Where UPDATE caches them.
    firmware: PathBuf,
    /// The device as its latest snapshot announced it, for UPDATE's offer.
    device: Option<BridgeCore>,
    /// The link held is held to one device (`link`'s `//!`).
    link_pinned: bool,
    /// The update under way.
    update: Option<UpdateTask>,
    /// The number of the latest download asked for.
    download_seq: u64,
    /// How the last update ended, until it is dismissed or the next starts.
    update_outcome: Option<UpdateOutcome>,
    /// How the link held, or last held, was opened.
    opening: Option<flow::Opening>,
    /// The incompatible device the last link opened gave up on, and how that link was opened, for
    /// UPDATE from its problem. Cleared by the next open.
    incompatible: Option<(BridgeCore, flow::Opening)>,
}

/// An update, as the task holds it.
enum UpdateTask {
    /// The download numbered `seq` runs.
    Downloading { seq: u64 },
    /// The images are downloaded, for the run about to start.
    Downloaded { images: Images },
    /// The update's task runs, and `stop` asks it to stop. `opened`: it runs on a link opened to an
    /// incompatible device's problem.
    Running { stop: watch::Sender<bool>, opened: bool },
}

/// The Map tab, as the task holds it.
struct MapShown {
    /// The map is on screen.
    visible: bool,
    /// The save-for-offline box is on screen.
    keep_shown: bool,
    /// The streets' keep is on screen.
    streets_keep_shown: bool,
    /// How many times it has come on screen.
    shows: u32,
    /// The trail's epoch: it moves whenever `shown` changes.
    epoch: u32,
    /// The capture shown: the one running, one a `Show` picked, or one that stopped while shown.
    shown: Option<PathBuf>,
    /// The follower's last word on this epoch.
    read: Option<Outcome>,
    /// What the follower reads.
    follow: watch::Sender<Follow>,
}

impl Core {
    fn new(
        deps: Deps,
        simulator: Simulator,
        before_prepare: Option<Hook>,
        follow: watch::Sender<Follow>,
    ) -> (Self, mpsc::UnboundedReceiver<Done>) {
        let (jobs, done) = mpsc::unbounded_channel();
        let version =
            deps.build.host_version.clone().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
        let involved = upload::involved(&deps.settings.saved().api_keys);
        let wdgwars_key = deps.settings.saved().api_keys.wdgwars.trim().to_owned();
        let wdgwars = deps.endpoints.wdgwars.clone();
        let territories = deps.dirs.data.join(TERRITORIES_FILE);
        let scans = deps.radio.map(|radio| Arc::new(Budgeted::new(radio)));
        let tab = Tab::new(Form::offline(&deps.settings));
        let core = Self {
            radio: scans.clone().map(|scans| scans as Arc<dyn Radio>),
            scans,
            picker: deps.picker,
            ports: deps.ports,
            settings: deps.settings,
            location: deps.location,
            wifi: deps.wifi,
            phone_wifi: false,
            bluetooth: deps.bluetooth,
            phone_bluetooth: false,
            cell: deps.cell,
            phone_cell: false,
            health: deps.health,
            space: deps.space,
            captures: deps.dirs.captures,
            build: deps.build,
            host: deps.host,
            simulator,
            at: At::NoBridge,
            held: Held::Nothing,
            over: None,
            view: None,
            waiting: None,
            announced: None,
            connect: ConnectModel::default(),
            unpaired: None,
            connecting_to: None,
            pairing_anchor: None,
            forgetting: None,
            sky: false,
            capture: None,
            summary: None,
            notice: None,
            notice_until: None,
            notices: 0,
            temp: deps.dirs.temp,
            version,
            batch: Batch::new(deps.endpoints),
            jobs,
            before_prepare,
            rows: Vec::new(),
            loaded: false,
            rows_error: None,
            rows_seq: 0,
            involved,
            cards: Vec::new(),
            job: None,
            upload_captures: 0,
            ticket: 0,
            map: MapShown {
                visible: false,
                keep_shown: false,
                streets_keep_shown: false,
                shows: 0,
                epoch: map::FIRST_EPOCH,
                shown: None,
                read: None,
                follow,
            },
            tab,
            form_live: false,
            releases: deps.releases,
            firmware: deps.dirs.data.join(update::FIRMWARE_DIR),
            device: None,
            link_pinned: false,
            update: None,
            download_seq: 0,
            update_outcome: None,
            opening: None,
            incompatible: None,
            overlay: Overlay::new(!wdgwars_key.is_empty(), deps.host),
            streets: StreetsKeep::new(deps.host),
            wdgwars_key,
            wdgwars,
            territories,
        };
        (core, done)
    }

    /// The model as of now.
    fn model(&self) -> AppModel {
        let stage = self.at.stage();
        let radios = self.phone_radios();
        let wants = Wants::of(stage, radios.can_start());
        let units = self.tab.units();
        let offer = self.offer();
        let running = self.update_running();
        let here = self.here();
        AppModel {
            stage,
            wants: Wants {
                location: wants.location
                    || self.map.visible
                    || self.map.keep_shown
                    || self.map.streets_keep_shown
                    || self.overlay.locating()
                    || self.streets.locating(),
                ..wants
            },
            link: LinkModel {
                kind: self.over,
                up: self.view.as_ref().is_some_and(|view| view.link.up),
                line: wording::link_line(
                    self.over,
                    self.view.as_ref(),
                    self.waiting.as_ref(),
                    self.host,
                ),
            },
            notice: self.notice.clone(),
            device: device::model(
                stage,
                self.over,
                self.view.as_ref(),
                &self.connect_shown(),
                self.pairing(),
                self.sky,
                units,
                UpdateShown {
                    offer: offer.as_ref(),
                    running: running.as_ref(),
                    outcome: self.update_outcome.as_ref(),
                },
                self.host,
            ),
            scan: scan::model(
                stage,
                self.over,
                self.view.as_ref(),
                self.summary.as_ref(),
                radios,
                units,
                self.host,
                self.settings.excluded_unreadable(),
            ),
            map: map::model(
                self.map.epoch,
                self.map.shown.as_deref(),
                self.map_live(),
                self.map.read,
                here,
                self.overlay.model(Instant::now(), Timestamp::now().as_second(), units),
                self.streets.model(
                    here.map(|here| (here.lat, here.lon)),
                    units,
                    Timestamp::now().as_second(),
                ),
            ),
            captures: self.captures_model(),
            settings: settings::model(
                &self.tab,
                &self.settings,
                stage,
                self.view.as_ref(),
                self.controls_live(),
            ),
        }
    }

    /// The phone's radios, as the sources the next capture would run.
    fn phone_radios(&self) -> PhoneRadios {
        PhoneRadios {
            wifi: PhoneRadio::new(self.wifi.is_some(), self.phone_wifi),
            bluetooth: PhoneRadio::new(self.bluetooth.is_some(), self.phone_bluetooth),
            cell: PhoneRadio::new(self.cell.is_some(), self.phone_cell),
        }
    }

    /// What UPDATE offers for the device and the view held, else for the incompatible device whose
    /// problem says to update it, or `None`.
    fn offer(&self) -> Option<Offer> {
        let tag = self.build.release_tag.as_deref();
        if let (Some(core), Some(view)) = (self.device.as_ref(), self.view.as_ref()) {
            return Some(Offer::of(offer::Device::from(core), &view.nodes, tag));
        }
        let (core, _) = self.incompatible.as_ref()?;
        let remedy = self.connect.problem.as_ref()?.remedy;
        (remedy == Remedy::UpdateBridge).then(|| Offer::of(offer::Device::from(core), &[], tag))
    }

    /// The update running, as the model shows it.
    fn update_running(&self) -> Option<UpdateRunning> {
        match self.update.as_ref()? {
            UpdateTask::Downloading { .. } | UpdateTask::Downloaded { .. } => {
                Some(update::downloading())
            }
            UpdateTask::Running { .. } => match &self.held {
                Held::Updating { progress, .. } => Some(progress.borrow().clone()),
                _ => None,
            },
        }
    }

    /// Where the phone is: the view's position, else the phone's own fix run, as of now.
    fn here(&self) -> Option<map::Here> {
        let position = self.view.as_ref().map(|view| &view.position);
        map::here(position, self.location.as_ref(), Timestamp::now().as_millisecond())
    }

    /// The Captures tab's model: the cards as last built, and the job.
    fn captures_model(&self) -> CapturesModel {
        CapturesModel {
            loaded: self.loaded,
            rows: self.cards.clone(),
            error: self.rows_error.clone(),
            job: self.job_model(),
        }
    }

    /// Build a card per row, for the capture running, the sites with keys and whether the excluded
    /// list is readable now.
    fn rebuild_cards(&mut self) {
        let (running, unreadable) = (self.running(), self.settings.excluded_unreadable());
        let card = |row: &CaptureRow| {
            let running = Some(row.path.as_path()) == running;
            captures::card(row, running, &self.involved, unreadable)
        };
        self.cards = self.rows.iter().map(card).collect();
    }

    /// Take `keys` as the saved ones, rebuilding the cards when the sites with keys changed, and
    /// telling the territory overlay when the WDGWars key changed.
    fn note_keys(&mut self, keys: &ApiKeys) {
        let involved = upload::involved(keys);
        if involved != self.involved {
            self.involved = involved;
            self.rebuild_cards();
        }
        let key = keys.wdgwars.trim();
        if key != self.wdgwars_key {
            key.clone_into(&mut self.wdgwars_key);
            let ask = self.overlay.key(!key.is_empty(), Instant::now());
            self.spawn_territory(ask);
        }
    }

    /// Read the saved keys again: [`Self::note_keys`] on the settings saved now.
    fn reread_keys(&mut self) {
        let keys = self.settings.saved().api_keys;
        self.note_keys(&keys);
    }

    /// The job's model. An upload canceled reads as none.
    fn job_model(&self) -> Option<JobModel> {
        match self.job.as_ref()? {
            Job::Shown(job) => Some(job.clone()),
            Job::Deleting { ticket, line, .. } => {
                Some(JobModel::DeleteConfirm { ticket: *ticket, line: line.clone() })
            }
            Job::Upload => {
                captures::upload_job(self.batch.stage(), self.upload_captures, self.host)
            }
        }
    }

    /// The connect as the model shows it: the search running, and the scan budget counted now.
    fn connect_shown(&self) -> ConnectModel {
        let held_for = self.scans.as_ref().and_then(|scans| scans.held_for(Instant::now()));
        ConnectModel {
            searching: matches!(self.held, Held::Surveying { .. }),
            retry_in_s: device::retry_in_s(held_for),
            find_hint: self
                .picker
                .is_some()
                .then(|| TextLine::new(wording::NOT_LISTED, Tone::Hint)),
            ..self.connect.clone()
        }
    }

    /// The pairing window the device last reported, counted down to now.
    fn pairing(&self) -> Option<PairingShown> {
        self.pairing_anchor.map(|(reported, at)| device::counted(reported, at.elapsed()))
    }

    /// When a count the model shows next moves: the pairing window's, or the scan budget's. While
    /// the map is visible with no view, the phone's own fix is read each second, as nothing else
    /// wakes the task when it moves, and so is `here` while a keep waits for a position.
    fn next_tick(&self) -> Option<Instant> {
        let now = Instant::now();
        let pairing = match self.pairing_anchor {
            Some((PairingShown::Open { secs }, at)) => {
                let next = now.duration_since(at).as_secs() + 1;
                (next <= u64::from(secs)).then(|| at + Duration::from_secs(next))
            }
            Some((PairingShown::Closed | PairingShown::UntilBonded, _)) | None => None,
        };
        let retry = self.scans.as_ref().and_then(|scans| scans.held_for(now)).map(|left| {
            let part = Duration::from_nanos(
                u64::try_from(left.as_nanos() % 1_000_000_000).unwrap_or_default(),
            );
            now + if part.is_zero() { Duration::from_secs(1) } else { part }
        });
        let here = (self.map.visible && self.view.is_none() && self.location.is_some())
            .then(|| now + Duration::from_secs(1));
        let locating = (self.overlay.locating() || self.streets.locating())
            .then(|| now + Duration::from_secs(1));
        [pairing, retry, here, locating].into_iter().flatten().min()
    }

    /// While a keep waits for a position, hand the overlay and the streets keep `here` and why the
    /// phone's location gives none, and start the territory keep the overlay returns. The loss is
    /// the phone's only while no view is held: `here` is the view's position then.
    fn locate_keep(&mut self) {
        if !self.overlay.locating() && !self.streets.locating() {
            return;
        }
        let here = self.here().map(|here| (here.lat, here.lon));
        let loss = if self.view.is_none() {
            self.location.as_ref().and_then(|feed| feed.view().loss)
        } else {
            None
        };
        let now = Instant::now();
        self.streets.located(here, loss, (now, Timestamp::now().as_second()));
        let job = self.overlay.located(here, loss, now);
        self.spawn_territory(job);
    }

    /// At launch, connect to the device remembered when this phone has reached it over Bluetooth,
    /// over a link that may not pair. A Bluetooth address remembered says it has, whichever link
    /// was used last. So does a device remembered without one when the saved link is Bluetooth, as
    /// after `remember device` goes off and on over Bluetooth (the module's `//!`).
    async fn launch(&mut self) {
        let memory = self.settings.memory();
        let reached = memory.recall_bluetooth().is_some()
            || (memory.recall().is_some()
                && self.settings.saved().bridge.link == Some(Link::Bluetooth));
        if self.radio.is_some() && reached {
            tracing::info!("connecting to the device remembered");
            self.clear_connect();
            self.feed(Event::Launch).await;
        }
        self.list_set_up();
    }

    /// The controls of the watch or the capture held, with its snapshots. None while an update
    /// runs: the watch keeps the link through the download but takes no command (the module's
    /// `//!`).
    fn commanded(&self) -> Option<(Controls, &watch::Receiver<Arc<Snapshot>>)> {
        if self.at == At::Updating {
            return None;
        }
        self.held_controls()
    }

    /// The controls of the watch or the capture held, with its snapshots, whatever the stage.
    /// Only the sky takes them while an update downloads: it sets which sentences the receiver
    /// sends, a setting each status poll writes again, so a download cut short leaves nothing half
    /// done, and the watch that runs on shows the sky the operator asked for.
    fn held_controls(&self) -> Option<(Controls, &watch::Receiver<Arc<Snapshot>>)> {
        match &self.held {
            Held::Watching { watch, snapshots } => Some((watch.controls(), snapshots)),
            Held::Capturing { session, snapshots } => Some((session.controls(), snapshots)),
            Held::Nothing
            | Held::Surveying { .. }
            | Held::Opening { .. }
            | Held::Linked { .. }
            | Held::Stopping { .. }
            | Held::Updating { .. } => None,
        }
    }

    /// The controls of the watch or the capture held, while they take commands.
    fn controls(&self) -> Option<Controls> {
        self.commanded().map(|(controls, _)| controls)
    }

    /// Whether a watch or a capture is held, whose controls take commands.
    fn controls_live(&self) -> bool {
        self.commanded().is_some()
    }

    /// Hold the problem `cause` names for the link being opened or held, and with a picker the
    /// device whose pairing it says is gone.
    fn link_problem(&mut self, cause: Cause<'_>) {
        if cause.is_unpaired() {
            self.hold_unpaired();
        }
        self.connect.problem =
            device::problem(cause, self.connecting_to.clone(), self.over, self.host);
    }

    /// Hold the problem `cause` names for a survey or a pick, which is on no link.
    fn search_problem(&mut self, cause: Cause<'_>) {
        self.connect.problem = device::problem(cause, None, None, self.host);
    }

    /// The operator asked for a device, or one announced itself: the last problem and steps go. A
    /// device whose pairing is gone stays held (the module's `//!`).
    fn clear_connect(&mut self) {
        self.connect.problem = None;
        self.connect.progress.clear();
    }

    /// The device the link is for, by its last two octets, when it is known.
    fn linking_to(&self) -> Option<[u8; 2]> {
        self.connecting_to.as_deref().and_then(device::octets_of)
    }

    /// Hold the device the link is for as one whose pairing is gone, where the platform has a
    /// picker to pair it again in.
    fn hold_unpaired(&mut self) {
        if self.picker.is_some() {
            self.unpaired = self.linking_to().or(self.unpaired);
        }
    }

    /// The link held is about to close, by the operator or because the transport ended: when it is
    /// down and its device's pairing is gone, the no-device screen says so. A problem already
    /// named, such as FORGET ALL PAIRINGS' own, stands. Read before the view is cleared, which
    /// tells a link that was held from one still being opened, whose problem is on screen.
    fn keep_unpaired(&mut self) {
        let gone = self.unpaired.is_some() && self.linking_to() == self.unpaired;
        if gone && self.view.is_some() && self.connect.problem.is_none() {
            let reason = reasons::DEVICE_FORGOT.to_owned();
            let why = NotReady::Down { reason, cause: DisconnectCause::StaleBond };
            self.link_problem(Cause::NotReady(&why));
        }
    }

    /// The device a `Connect` to `bridge` picks again rather than connects to: the one held as
    /// unpaired, when `bridge` names it, or names none and it is the device remembered or none is.
    fn picks_again(&self, bridge: Option<&str>) -> Option<[u8; 2]> {
        let unpaired = self.unpaired?;
        let meant = match bridge {
            Some(key) => device::octets_of(key) == Some(unpaired),
            None => {
                let remembered = self.settings.memory().recall();
                remembered.is_none_or(|mac| [mac[4], mac[5]] == unpaired)
            }
        };
        meant.then_some(unpaired)
    }

    /// Tell the operator `line`, replacing any notice, until [`NOTICE_FOR`] has passed. It takes
    /// the next number (the module's `//!`).
    fn say(&mut self, line: TextLine) {
        self.notices += 1;
        self.notice = Some(Notice { id: self.notices, line });
        self.notice_until = Some(Instant::now() + NOTICE_FOR);
    }

    /// Take `intent`. A Start the Scan tab locks is refused here, saying why.
    async fn intent(&mut self, intent: Intent) {
        tracing::debug!(?intent, "intent");
        let intent = match intent {
            Intent::Captures(intent) => return self.captures_intent(intent).await,
            Intent::Settings(intent) => return self.settings_intent(intent),
            Intent::Map(intent) => return self.map_intent(intent),
            Intent::Device(_) | Intent::Scan(_) => intent,
        };
        // Later stages lock it too, and the flow says why, in words of its own while updating.
        if let Intent::Scan(ScanIntent::Start { bluetooth, .. }) = intent
            && matches!(self.at, At::NoBridge | At::Connecting | At::Idle | At::Summary(_))
            && let Some(why) = self.start_lock(bluetooth)
        {
            self.say(why);
            return;
        }
        if let Intent::Device(DeviceIntent::Update) = intent
            && (self.at.unlinked() || matches!(self.at, At::Idle | At::Summary(Rig::Device)))
        {
            let up = device::reachable(self.over, self.view.as_ref());
            let offered = device::offer(self.at.stage(), self.offer().as_ref(), up);
            match (offered.map(|offered| offered.lock), self.at.unlinked()) {
                // No offer with nothing linked: the flow says a device is needed.
                (None, true) => {}
                (None, false) => {
                    self.say(TextLine::new(update_words::NOTHING_TO_UPDATE, Tone::Hint));
                    return;
                }
                (Some(Some(lock)), _) => {
                    self.say(TextLine::new(lock.text, Tone::Warning));
                    return;
                }
                (Some(None), true) => {
                    self.feed(Event::UpdateIncompatible).await;
                    return;
                }
                (Some(None), false) => {}
            }
        }
        if let Intent::Device(DeviceIntent::DismissUpdate) = intent {
            if self.update.is_none() {
                self.update_outcome = None;
            }
            return;
        }
        if let Intent::Device(DeviceIntent::ConnectUsb) = intent
            && (self.at.unlinked() || self.at == At::Connecting)
            && !self.usb_offered()
        {
            self.say(TextLine::new(wording::NO_USB_PORT, Tone::Warning));
            return;
        }
        let again = match &intent {
            Intent::Device(DeviceIntent::Connect { bridge }) => self.picks_again(bridge.as_deref()),
            _ => None,
        };
        if let Intent::Device(
            DeviceIntent::FindBridges | DeviceIntent::Connect { .. } | DeviceIntent::ConnectUsb,
        ) = intent
            // Refused then, so the last problem still holds.
            && !self.at.phone_only_runs()
        {
            self.clear_connect();
        }
        if let Some(octets) = again {
            self.feed(Event::PairAgain { octets }).await;
            return;
        }
        if let Intent::Device(DeviceIntent::Connect { bridge: None }) = intent
            && self.settings.memory().recall().is_none()
        {
            self.feed(Event::FindToConnect).await;
            return;
        }
        self.feed(Event::Intent(intent)).await;
    }

    /// Why a Start is locked now, scanning Bluetooth beside Wi-Fi when `bluetooth`, or `None` when
    /// its capture could start.
    fn start_lock(&self, bluetooth: bool) -> Option<TextLine> {
        let (stage, view) = (self.at.stage(), self.view.as_ref());
        let unreadable = self.settings.excluded_unreadable();
        scan::start_lock(stage, self.over, view, self.phone_radios(), unreadable).of(bluetooth)
    }

    /// Whether the phone offers anything on its USB port. Whether that is the device is the
    /// transport's to find out.
    fn usb_offered(&self) -> bool {
        let Some(ports) = &self.ports else { return false };
        match ports.list() {
            Ok(listed) => !listed.is_empty(),
            Err(error) => {
                tracing::warn!(%error, "listing the phone's USB port");
                false
            }
        }
    }

    /// Take what the held thing said.
    async fn heard(&mut self, heard: Heard) {
        match heard {
            Heard::Ready(waited) => self.ready(waited).await,
            Heard::Snapshot(true) => self.snapshot().await,
            Heard::Snapshot(false) => {
                let why = self.why_ended();
                if why == Event::Ended {
                    self.keep_no_bond();
                }
                self.feed(why).await;
            }
            Heard::Stopped(ended) => self.stopped(*ended).await,
            Heard::Surveyed(ended) => self.surveyed(ended).await,
            // The model reads the progress.
            Heard::UpdateProgress => {}
            Heard::Updated(ended) => self.updated(*ended).await,
        }
    }

    /// Why the watch or the capture held ended unasked: its last snapshot says when a capture ended
    /// itself, and otherwise the transport ended, or with no device, the capture's task did.
    fn why_ended(&self) -> Event {
        match &self.held {
            Held::Capturing { snapshots, .. } if snapshots.borrow().stopping.is_some() => {
                Event::StoppedItself
            }
            _ => Event::Ended,
        }
    }

    /// The transport ended: when it ended for want of this phone's pairing, which the last view's
    /// link fault says, the no-device screen offers to pair again (the module's `//!`). Read
    /// before the flow closes the link, which clears the view.
    fn keep_no_bond(&mut self) {
        let faults = self.view.as_ref().map(|view| view.faults.as_slice()).unwrap_or_default();
        let detail = faults.iter().find_map(|fault| match fault {
            Fault::LinkDown(LinkFault { kind: LinkFaultKind::NoBond, detail }) => Some(detail),
            _ => None,
        });
        if let Some(detail) = detail {
            let why = NotReady::Down { reason: detail.clone(), cause: DisconnectCause::NoBond };
            self.link_problem(Cause::NotReady(&why));
        }
    }

    /// The survey or the pick ended: fill the picker, and with a survey to connect, connect the one
    /// heard. Where the scan wanted location, the picker holds what the phone lists beside that
    /// problem, and connects none of it (the module's `//!`).
    async fn surveyed(&mut self, ended: Result<Searched, JoinError>) {
        let connect_one = match std::mem::take(&mut self.held) {
            Held::Surveying { connect_one, .. } => connect_one,
            other => {
                self.held = other;
                return;
            }
        };
        self.connect.searched = true;
        match ended {
            Ok(Searched::Picked { again, picked, listed }) => {
                self.picked(again, picked, &listed).await;
            }
            Ok(Searched::Surveyed(Ok(Survey { found, unheard }))) => {
                self.list(&found);
                if let Some(error) = unheard {
                    tracing::warn!(%error, listed = self.connect.nearby.len(), "survey");
                    self.search_problem(Cause::Survey(&error));
                    return;
                }
                tracing::info!(heard = self.connect.nearby.len(), "survey");
                match self.connect.nearby.as_slice() {
                    [] => self.search_problem(Cause::NoneHeard),
                    [one] if connect_one => {
                        let connect = Some(one.key.clone());
                        self.feed(Event::Surveyed { connect }).await;
                    }
                    // The picker is filled, for the operator to pick.
                    [_, ..] => {}
                }
            }
            Ok(Searched::Surveyed(Err(error))) => {
                tracing::warn!(%error, "survey");
                self.search_problem(Cause::Survey(&error));
            }
            Err(error) => tracing::error!(%error, "the survey's task"),
        }
    }

    /// The platform's picker closed: list the devices the OS holds paired, and connect the one
    /// picked, which the operator chose there. One that failed to offer the device ending in
    /// `again` names it, so TRY AGAIN picks it.
    async fn picked(
        &mut self,
        again: Option<[u8; 2]>,
        picked: Result<Option<Sighting>, RadioError>,
        listed: &[Sighting],
    ) {
        self.list(listed);
        let key = |octets: [u8; 2]| mac::octets(&octets).to_string();
        match picked {
            Ok(Some(device)) => {
                self.unpaired = self.unpaired.filter(|&octets| octets != device.octets);
                let key = key(device.octets);
                tracing::info!(device = key, "picked");
                self.feed(Event::Surveyed { connect: Some(key) }).await;
            }
            Ok(None) => tracing::info!(listed = listed.len(), "the picker closed, none picked"),
            Err(error) => {
                tracing::warn!(%error, "the picker");
                let over = again.map(|_| LinkOver::Bluetooth);
                self.connect.problem =
                    device::problem(Cause::Survey(&error), again.map(key), over, self.host);
            }
        }
    }

    /// Fill the picker with `found`, the device the settings remember marked.
    fn list(&mut self, found: &[Sighting]) {
        let octets: Vec<[u8; 2]> = found.iter().map(|sighting| sighting.octets).collect();
        self.connect.nearby = device::nearby(&octets, self.settings.memory().recall());
    }

    /// Whether no device is connected, being connected or searched for, and no capture runs.
    const fn rests(&self) -> bool {
        matches!((self.at, &self.held), (At::NoBridge, Held::Nothing))
    }

    /// With a picker, ask the OS for the devices set up, reporting on the job channel, when nothing
    /// is connected or under way (the module's `//!`).
    fn list_set_up(&self) {
        let (Some(radio), Some(_), true) = (self.radio.clone(), &self.picker, self.rests()) else {
            return;
        };
        let jobs = self.jobs.clone();
        tokio::spawn(async move {
            let listed = ble::beside_listed(&*radio, Vec::new()).await;
            let _ = jobs.send(Done::SetUp(listed));
        });
    }

    /// A round of the wait for the bridge ended.
    async fn ready(&mut self, waited: ReadyWaited) {
        let notices = match &mut self.held {
            Held::Opening { notices, .. } => std::mem::take(notices),
            _ => Vec::new(),
        };
        for notice in notices {
            let (text, cause) = match notice {
                ReadyNotice::Pairing(text) => (text, Cause::Pairing),
                ReadyNotice::Through(text) => {
                    self.connect.progress.push(TextLine::new(text.clone(), Tone::Hint));
                    (text, Cause::Through)
                }
            };
            tracing::info!(text, "the wait for the device");
            self.waiting = Some(TextLine::new(text, Tone::Hint));
            self.link_problem(cause);
        }
        match waited.ready {
            Ok(Some(info)) => {
                tracing::info!(firmware = info.fw_version, "the device announced itself");
                self.announced = Some(info);
                self.unpaired = None;
                self.clear_connect();
                self.feed(Event::Announced).await;
            }
            // No bridge yet, and nothing new to say: another round. It names nothing, so it
            // replaces no named cause (the module's `//!`).
            Ok(None) => {
                if self.connect.problem.is_none() {
                    self.link_problem(Cause::Silent);
                }
            }
            // A transport that found no pairing, or whose pairing request the operator did not
            // accept, has ended: nothing retries it, and another round would hear only its end.
            Err(
                why @ (NotReady::Closed
                | NotReady::Incompatible(_)
                | NotReady::Down {
                    cause: DisconnectCause::NoBond | DisconnectCause::PairingNotAccepted,
                    ..
                }),
            ) => {
                if let (NotReady::Incompatible(core), Some(opening)) = (&why, &self.opening) {
                    self.incompatible = Some((*core, opening.clone()));
                }
                let text = wording::not_ready(&why, self.host);
                tracing::warn!(text, "the wait for the device ended");
                self.say(TextLine::new(text, Tone::Fault));
                self.link_problem(Cause::NotReady(&why));
                self.feed(Event::GaveUp).await;
            }
            // The transport retries, and logs why: the problem says it, and the wait goes on. A
            // notice from before the failure is over (the module's `//!`).
            Err(why) => {
                self.waiting = None;
                let several = matches!(
                    why,
                    NotReady::Down { cause: DisconnectCause::SeveralAdvertising, .. }
                        | NotReady::Retried { cause: DisconnectCause::SeveralAdvertising, .. }
                );
                if several {
                    self.feed(Event::SeveralAdvertising).await;
                } else {
                    self.link_problem(Cause::NotReady(&why));
                }
            }
        }
    }

    /// The watch or the capture published a snapshot.
    async fn snapshot(&mut self) {
        let (snapshot, capturing) = match &mut self.held {
            Held::Watching { snapshots, .. } => (snapshots.borrow_and_update().clone(), false),
            Held::Capturing { snapshots, .. } => (snapshots.borrow_and_update().clone(), true),
            _ => return,
        };
        let host = self.over.map_or(HostLink::None, |over| link::link(over).into());
        let view = View::of(&snapshot, host);
        self.device = snapshot.bridge.as_ref().map(BridgeInfo::core);
        self.anchor(view.bridge_status.map(|status| status.pairing));
        let answered = self.view.as_ref().and_then(|view| view.answers.power.as_ref());
        if let Some(answer) = &view.answers.power
            && answered.map(|before| before.id) != Some(answer.id)
        {
            self.say(wording::power_answered(answer));
        }
        let formatted = self.view.as_ref().and_then(|view| view.answers.sd.as_ref());
        if let Some(answer) = &view.answers.sd
            && formatted.map(|before| before.id) != Some(answer.id)
        {
            self.say(settings_words::sd_answered(answer.outcome));
        }
        let was_up = self.view.as_ref().map(|view| view.link.up);
        let (up, awaiting) = (view.link.up, view.awaiting_fix);
        let seen = Seen {
            up,
            dropped: was_up == Some(true) && !up,
            status: view.bridge_status.map(|status| (status.uptime_ms, status.bonds)),
            stale_bond: view.faults.iter().any(|fault| {
                matches!(fault, Fault::LinkDown(LinkFault { kind: LinkFaultKind::StaleBond, .. }))
            }),
        };
        if up {
            self.unpaired = None;
        } else if view.faults.iter().any(says_unpaired) {
            self.hold_unpaired();
        }
        self.view = Some(view);
        if self.forgot(seen).await {
            return;
        }
        match (was_up, up) {
            (Some(true), false) => self.feed(Event::LinkDropped).await,
            (Some(false), true) => self.feed(Event::LinkBack).await,
            _ => {}
        }
        if capturing && !awaiting && matches!(self.at, At::WaitingForFix(_)) {
            self.feed(Event::FixHeld).await;
        }
    }

    /// Anchor the pairing window the device reports, `reported`, when it differs from the last.
    fn anchor(&mut self, reported: Option<PairingShown>) {
        match reported {
            None => self.pairing_anchor = None,
            Some(reported) => {
                if self.pairing_anchor.map(|(anchored, _)| anchored) != Some(reported) {
                    self.pairing_anchor = Some((reported, Instant::now()));
                }
            }
        }
    }

    /// The stop ended.
    async fn stopped(&mut self, ended: Result<Result<SessionEnd, Panicked>, JoinError>) {
        // The stop's handle has finished, and is polled no more.
        self.held = Held::Nothing;
        let link = match ended {
            Ok(Ok(end)) => {
                log_stop(&end);
                let file = self.capture_file().unwrap_or_default();
                self.summary = Some(SummaryModel::of(file, &end.report, end.reason, &end.stats));
                // No snapshot is read during a stop, so this is what says the link came back.
                if end.bridge.is_some() {
                    self.unpaired = None;
                }
                match end.link {
                    Some(link) => {
                        let ended = link.ended();
                        self.held = Held::Linked { link, bridge: end.bridge };
                        if ended { LinkAfter::Ended } else { LinkAfter::Open }
                    }
                    None => {
                        // No watch follows to show anything newer (the module's `//!`).
                        self.view = None;
                        LinkAfter::Never
                    }
                }
            }
            Ok(Err(error)) => {
                tracing::error!(%error, "stopping the capture");
                LinkAfter::Lost
            }
            Err(error) => {
                tracing::error!(%error, "stopping the capture");
                LinkAfter::Lost
            }
        };
        self.feed(Event::Stopped(link)).await;
        self.refresh();
    }

    /// Step the flow on `event`, and run each effect, stepping again on what each came to. The
    /// cards are rebuilt when the capture running changed, and the map follows it: a scan that
    /// starts is shown, replacing any capture picked, and one that stops while shown stays, read
    /// once more. One that came to `NoBridge` lists the devices set up, once its effects have
    /// closed the link.
    async fn feed(&mut self, event: Event) {
        let was_running = self.running().map(Path::to_path_buf);
        let before = self.at;
        self.step(event).await;
        if self.running() != was_running.as_deref() {
            self.rebuild_cards();
            if self.running().is_some() {
                self.pick_map();
            } else {
                // The live read does not say how the saved capture reads: it loads until the
                // follower's last read does, which a hidden map holds until it is shown.
                if self.map.shown.is_some() && self.map.shown == was_running {
                    self.map.read = None;
                }
                self.send_follow();
            }
        }
        if before != At::NoBridge {
            self.list_set_up();
        }
    }

    /// [`Self::feed`]'s steps.
    async fn step(&mut self, event: Event) {
        let mut events = VecDeque::from([event]);
        while let Some(event) = events.pop_front() {
            let before = self.at;
            let (at, effects) = flow::step(before, event);
            self.at = at;
            if before.stage() == Stage::Summary && at.stage() != Stage::Summary {
                self.summary = None;
            }
            // A clear's end is heard only between captures, on the link it was sent over.
            if !matches!(at, At::Idle | At::Summary(Rig::Device)) {
                self.forgetting = None;
            }
            for effect in effects {
                if let Some(next) = self.run(effect).await {
                    events.push_back(next);
                }
            }
        }
    }

    /// Run `effect`, returning what it came to when the flow needs to hear it.
    async fn run(&mut self, effect: Effect) -> Option<Event> {
        match effect {
            Effect::Open(opening) => self.open(&opening).await,
            Effect::Survey { connect_one } => {
                self.survey(connect_one, None).await;
                None
            }
            Effect::PairAgain { octets } => {
                self.survey(false, Some(octets)).await;
                None
            }
            Effect::OpenPairing => {
                self.open_pairing();
                None
            }
            Effect::PowerCycle { slot } => {
                self.power_cycle(slot);
                None
            }
            Effect::ForgetPairings => {
                self.forget_pairings();
                None
            }
            Effect::ShowSky(on) => {
                self.sky = on;
                // With an update's task held, the next watch takes `self.sky`.
                if let Some((controls, _)) = self.held_controls() {
                    controls.show_sky(on);
                }
                None
            }
            Effect::Close => {
                self.close().await;
                None
            }
            Effect::Watch => {
                self.watch();
                None
            }
            Effect::StartCapture { rig, bluetooth, utc_offset_s } => {
                Some(self.start_capture(rig, bluetooth, utc_offset_s).await)
            }
            Effect::SkipFixWait => {
                if let Held::Capturing { session, .. } = &self.held
                    && session.controls().command(Command::StartWithoutFix).is_err()
                {
                    self.say(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
                }
                None
            }
            Effect::StopCapture => {
                match std::mem::take(&mut self.held) {
                    Held::Capturing { session, .. } => {
                        self.end_sources();
                        self.held = Held::Stopping { stop: tokio::spawn(session.stop()) };
                    }
                    other => self.held = other,
                }
                None
            }
            Effect::Download => self.download(),
            Effect::RunUpdate => self.run_update().await,
            Effect::StopUpdate => self.stop_update(),
            Effect::Say(said) => {
                let file = self.capture_file();
                self.say(wording::said(said, file.as_deref()));
                None
            }
        }
    }

    /// Survey for the devices nearby, or with a picker run a pick, which offers the device ending
    /// in `again` again. Either ends any held first.
    async fn survey(&mut self, connect_one: bool, again: Option<[u8; 2]>) {
        self.end_survey().await;
        if !matches!(self.held, Held::Nothing) {
            tracing::warn!("a survey asked for with a link held");
            return;
        }
        let Some(radio) = self.radio.clone() else {
            self.say(TextLine::new(wording::NO_RADIO, Tone::Fault));
            return;
        };
        let task =
            match self.picker.clone() {
                Some(picker) => tokio::spawn(pick(picker, radio, again)),
                None => tokio::spawn(async move {
                    Searched::Surveyed(ble::survey(&*radio, SURVEY_FOR).await)
                }),
            };
        self.held = Held::Surveying { task, connect_one };
    }

    /// End a survey or a pick held: abort its task, and stop the scan it may have started.
    async fn end_survey(&mut self) {
        if !matches!(self.held, Held::Surveying { .. }) {
            return;
        }
        if let Held::Surveying { task, .. } = std::mem::take(&mut self.held) {
            task.abort();
        }
        if let Some(radio) = &self.radio {
            radio.stop_scan().await;
        }
    }

    /// Open the device's pairing window, on the link held while it is up.
    fn open_pairing(&mut self) {
        let up = self.view.as_ref().is_some_and(|view| view.link.up);
        match self.controls() {
            Some(controls) if up => {
                if controls.command(Command::OpenPairing).is_err() {
                    self.say(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
                }
            }
            Some(_) | None => self.say(TextLine::new(wording::LINK_DOWN, Tone::Warning)),
        }
    }

    /// Have the device forget every pairing it keeps, on the link held while it is up.
    fn forget_pairings(&mut self) {
        let up = self.view.as_ref().is_some_and(|view| view.link.up);
        match (self.controls(), self.over) {
            (Some(controls), Some(over)) if up => {
                if controls.command(Command::ClearBonds).is_err() {
                    self.say(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
                } else {
                    tracing::info!(?over, "forgetting every pairing the device keeps");
                    let status = self.view.as_ref().and_then(|view| view.bridge_status);
                    let sent = Forgetting::sent(over, status.map(|status| status.uptime_ms));
                    self.forgetting = Some(sent);
                }
            }
            _ => self.say(TextLine::new(wording::LINK_DOWN, Tone::Warning)),
        }
    }

    /// Follow FORGET ALL PAIRINGS on what a snapshot showed, `seen` (the module's `//!`). True
    /// when the device dropped this phone for its pairing and the flow closed the link, leaving the
    /// problem that says to forget the device.
    async fn forgot(&mut self, seen: Seen) -> bool {
        let Some(forgetting) = self.forgetting else { return false };
        match forgetting.heard(seen) {
            Forgot::Waiting(forgetting) => {
                self.forgetting = Some(forgetting);
                false
            }
            Forgot::Dropped => {
                self.forgetting = None;
                tracing::info!("the device dropped this phone after forgetting every pairing");
                self.link_problem(Cause::ForgotAll);
                self.feed(Event::Forgot).await;
                true
            }
            Forgot::Forgotten => {
                self.forgetting = None;
                // The simulator's device is not the one remembered.
                if self.over == Some(LinkOver::Usb) {
                    self.settings.memory().forget_bluetooth();
                }
                self.say(TextLine::new(wording::forgotten_all(self.host), Tone::Ok));
                false
            }
            Forgot::NotForgotten => {
                self.forgetting = None;
                tracing::warn!("the device still keeps a pairing after forgetting every pairing");
                self.say(TextLine::new(wording::NOT_FORGOTTEN, Tone::Warning));
                false
            }
        }
    }

    /// Power-cycle the node in `slot`, when its card allows it and the link is up as it arrives.
    fn power_cycle(&mut self, slot: u8) {
        let Some(view) = &self.view else {
            self.say(TextLine::new(wording::LINK_DOWN, Tone::Warning));
            return;
        };
        let Some(row) = view.nodes.iter().find(|row| row.slot.index == slot) else {
            self.say(TextLine::new(wording::NO_NODE_IN_SLOT, Tone::Warning));
            return;
        };
        let lock = wording::power_cycle_lock(row.power_cycle);
        let locked = lock.or_else(|| (!view.link.up).then_some(wording::LINK_DOWN));
        if let Some(why) = locked {
            self.say(TextLine::new(why, Tone::Warning));
            return;
        }
        let (Some(slot), Some(controls)) = (Slot::from_u8(slot), self.controls()) else {
            self.say(TextLine::new(wording::LINK_DOWN, Tone::Warning));
            return;
        };
        if controls.command(Command::PowerCycle { slot }).is_err() {
            self.say(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
        }
    }

    /// Open `opening`'s link, and wait for the bridge on it, ending any survey held first.
    async fn open(&mut self, opening: &flow::Opening) -> Option<Event> {
        self.end_survey().await;
        let over = link::over(opening);
        self.connecting_to = match opening {
            flow::Opening::Bluetooth { bridge: Some(key), .. } => Some(key.clone()),
            flow::Opening::Bluetooth { bridge: None, .. } => {
                self.settings.memory().recall().map(device::key_of)
            }
            // A USB device's address is not known until it answers.
            flow::Opening::Usb | flow::Opening::Simulated { .. } => None,
        };
        self.pairing_anchor = None;
        self.forgetting = None;
        self.opening = Some(opening.clone());
        self.incompatible = None;
        self.settings = match over {
            LinkOver::Bluetooth => self.settings.clone().over(Link::Bluetooth),
            LinkOver::Usb => self.settings.clone().over(Link::Usb),
            LinkOver::Simulated => self.settings.clone().simulated(),
        };
        self.view = None;
        self.device = None;
        self.waiting = None;
        self.announced = None;
        let (radio, ports) = (self.radio.as_ref(), self.ports.as_ref());
        match link::open(opening, radio, ports, &self.simulator, &self.settings) {
            Ok(link::Opened { link, pinned }) => {
                self.over = Some(over);
                self.link_pinned = pinned;
                self.held = Held::Opening { link, notices: Vec::new() };
                let connecting = match over {
                    LinkOver::Bluetooth => {
                        Some(wording::connecting_to(self.connecting_to.as_deref()))
                    }
                    LinkOver::Usb => Some(wording::CONNECTING_USB.to_owned()),
                    LinkOver::Simulated => None,
                };
                let steps = connecting.map(|step| TextLine::new(step, Tone::Hint));
                self.connect.progress.extend(steps);
                None
            }
            Err(why) => {
                tracing::warn!(why, "the link did not open");
                self.say(TextLine::new(why, Tone::Fault));
                Some(Event::OpenFailed)
            }
        }
    }

    /// Let go of what is held: stop a capture or a watch, and close the link.
    async fn close(&mut self) {
        self.keep_unpaired();
        self.end_sources();
        let link = match std::mem::take(&mut self.held) {
            Held::Nothing => None,
            Held::Surveying { task, .. } => {
                task.abort();
                if let Some(radio) = &self.radio {
                    radio.stop_scan().await;
                }
                None
            }
            Held::Opening { link, .. } | Held::Linked { link, .. } => Some(link),
            Held::Watching { watch, .. } => match watch.stop().await {
                Ok(end) => Some(end.link),
                Err(error) => {
                    tracing::error!(%error, "stopping the watch");
                    None
                }
            },
            Held::Capturing { session, .. } => Self::link_after(session.stop().await),
            Held::Stopping { stop } => match stop.await {
                Ok(ended) => Self::link_after(ended),
                Err(error) => {
                    tracing::error!(%error, "stopping the capture");
                    None
                }
            },
            Held::Updating { task, .. } => {
                // Dropping the stop's sender stops what takes a stop now, and ends the nodes step
                // after a device's install at once (`crate::update`'s `//!`).
                if let Some(UpdateTask::Running { .. }) = &self.update {
                    self.update = None;
                }
                match task.await {
                    Ok(updated) => {
                        self.update_outcome = Some(updated.outcome);
                        updated.link
                    }
                    Err(error) => {
                        tracing::error!(%error, "the update's task");
                        None
                    }
                }
            }
        };
        // A download still running is dropped: its report no longer counts.
        if let Some(UpdateTask::Downloading { .. } | UpdateTask::Downloaded { .. }) = self.update {
            let closed = TextLine::new(update_words::CLOSED_NOTHING_SENT, Tone::Warning);
            self.update_outcome = Some(UpdateOutcome::said(closed));
        }
        self.update = None;
        if let Some(link) = link {
            link.close().await;
            tracing::info!("link closed");
        }
        self.over = None;
        self.view = None;
        self.device = None;
        self.waiting = None;
        self.announced = None;
        self.pairing_anchor = None;
        self.forgetting = None;
    }

    /// The link a stop gave back, logging what it wrote.
    fn link_after(ended: Result<SessionEnd, Panicked>) -> Option<LinkHandle> {
        match ended {
            Ok(end) => {
                log_stop(&end);
                end.link
            }
            Err(error) => {
                tracing::error!(%error, "stopping the capture");
                None
            }
        }
    }

    /// Start a watch on the link held.
    fn watch(&mut self) {
        let (link, bridge) = match std::mem::take(&mut self.held) {
            Held::Opening { link, .. } => (link, self.announced.take()),
            Held::Linked { link, bridge } => (link, bridge),
            other => {
                self.held = other;
                return;
            }
        };
        let over = self.over.unwrap_or(LinkOver::Simulated);
        let position = self.sources(Rig::Device).chain(DEFAULT_MAX_AGE);
        let health = self.health();
        let watch = Watch::start(
            link,
            link::host_link(over),
            bridge,
            position,
            health,
            self.settings.clone(),
        );
        watch.controls().show_sky(self.sky);
        let snapshots = watch.snapshots();
        self.held = Held::Watching { watch, snapshots };
    }

    /// What a capture on `rig` starts over: the link of the watch held, stopped first, with the
    /// bridge it still had announced, or nothing with no device, any survey ended first. Otherwise
    /// what the flow hears instead.
    async fn link_to_start(
        &mut self,
        rig: Rig,
    ) -> Result<(Option<LinkHandle>, Option<BridgeInfo>), Event> {
        if rig == Rig::PhoneOnly {
            self.end_survey().await;
        }
        match (rig, std::mem::take(&mut self.held)) {
            (Rig::PhoneOnly, Held::Nothing) => Ok((None, None)),
            (Rig::Device, Held::Watching { watch, .. }) => match watch.stop().await {
                Ok(end) => Ok((Some(end.link), end.bridge)),
                Err(error) => {
                    tracing::error!(%error, "stopping the watch");
                    Err(Event::WatchFailed)
                }
            },
            (_, other) => {
                // A device's capture starts from a watch, and one with none from nothing.
                self.held = other;
                Err(Event::Refused(Refusal::Store))
            }
        }
    }

    /// Start a capture on `rig`, named for the phone's local second: on the watch's link, or with
    /// no device, from the phone's radios alone.
    async fn start_capture(&mut self, rig: Rig, bluetooth: bool, utc_offset_s: i32) -> Event {
        let (link, bridge) = match self.link_to_start(rig).await {
            Ok(over) => over,
            Err(instead) => return instead,
        };
        let path = match self.capture_path(utc_offset_s) {
            Ok(path) => path,
            Err(why) => {
                self.say(TextLine::new(why, Tone::Fault));
                if let Some(link) = link {
                    self.held = Held::Linked { link, bridge };
                }
                return Event::Refused(Refusal::Store);
            }
        };
        let (host_link, simulated) = match rig {
            Rig::Device => {
                let over = self.over.unwrap_or(LinkOver::Simulated);
                (link::host_link(over), over == LinkOver::Simulated)
            }
            Rig::PhoneOnly => (Some(HostLink::None), false),
        };
        let saved = self.settings.saved();
        let sources = self.sources(rig);
        let (feeds, bluetooth_source) = self.start_sources(bluetooth);
        let config = SessionConfig {
            store: StoreConfig::new(&path),
            space: (self.space)(&path),
            notes: None,
            test_data: simulated,
            link: host_link,
            position: sources.chain(DEFAULT_MAX_AGE),
            bluetooth,
            wait_for_fix: sources.waits_for_fix(self.settings.waits_for_fix(), simulated),
            record_raw: false,
            // A deaf node is recalibrated once; only `wartui run` has a flag that keeps it.
            recover_deaf: true,
            excluded_ssids: saved.excluded_ssids,
            gps_rate_hz: saved.gps.rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ),
            gps_aid_dir: None,
            clock_trusted: true,
            build: Some(self.build.clone()),
            sources: feeds,
            bluetooth_source,
        };
        let waits_for_fix = config.wait_for_fix;
        let (announced, health) = (bridge.clone(), self.health());
        match Session::start(config, link, announced, health, self.settings.clone()) {
            Ok(session) => {
                tracing::info!(db = %path.display(), bluetooth, ?rig, "capture started");
                self.capture = Some(path);
                self.summary = None;
                session.controls().show_sky(self.sky);
                let snapshots = session.snapshots();
                self.held = Held::Capturing { session, snapshots };
                self.refresh();
                Event::Started { waits_for_fix }
            }
            Err(Refused { reason, link }) => {
                let (why, refusal) = match &reason {
                    SessionRefusal::Store(error) => {
                        tracing::warn!(db = %path.display(), %error, "creating the capture");
                        (wording::CAPTURE_NOT_CREATED.to_owned(), Refusal::Store)
                    }
                    SessionRefusal::NoSpace { free } => (wording::no_space(*free), Refusal::Store),
                    SessionRefusal::NoSource(missing) => {
                        (wording::no_source(*missing).to_owned(), Refusal::Store)
                    }
                    SessionRefusal::Incompatible(core) => (
                        wording::incompatible(core.version, BRIDGE_VERSION, core.standing),
                        Refusal::Incompatible,
                    ),
                };
                tracing::warn!(why, "the capture did not start");
                self.end_sources();
                self.say(TextLine::new(why, Tone::Fault));
                if let Some(link) = link {
                    self.held = Held::Linked { link: *link, bridge };
                }
                Event::Refused(refusal)
            }
        }
    }

    /// A new capture's path in the captures directory, created first, for the local second
    /// `utc_offset_s` from UTC now, or UTC's own when that is no real offset.
    fn capture_path(&self, utc_offset_s: i32) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.captures).map_err(|error| {
            tracing::warn!(dir = %self.captures.display(), %error, "creating the captures directory");
            wording::CAPTURE_NOT_CREATED.to_owned()
        })?;
        let offset = Offset::from_seconds(utc_offset_s).unwrap_or(Offset::UTC);
        let local = offset.to_datetime(Timestamp::now());
        Ok(self.captures.join(capture::dated_path(local)))
    }

    /// The capture file's name, of the capture running or the last.
    fn capture_file(&self) -> Option<String> {
        let path = self.capture.as_ref()?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    }

    /// Where a watch or a capture on `rig` places rows: the bridge's receiver, with one to have it,
    /// then the phone's location.
    fn sources(&self, rig: Rig) -> Sources {
        Sources {
            bridge: match rig {
                Rig::Device => Some(Gps::bridged(DEFAULT_MAX_AGE)),
                Rig::PhoneOnly => None,
            },
            platform: self.location.clone(),
            ..Sources::default()
        }
    }

    /// The phone's sources for a capture starting, each with a fresh feed when its switch is on and
    /// the phone has it: its Wi-Fi, its Bluetooth in a capture started with `bluetooth`, and its
    /// cell towers. Beside them, the source that has the run's Bluetooth, if one does.
    fn start_sources(&self, bluetooth: bool) -> (Vec<SightingFeed>, Option<SourceId>) {
        let wifi = self.wifi.as_ref().filter(|_| self.phone_wifi).map(PhoneWifi::install);
        let bluetooth = self
            .bluetooth
            .as_ref()
            .filter(|_| self.phone_bluetooth && bluetooth)
            .map(PhoneBluetooth::install);
        let bluetooth_source = bluetooth.as_ref().map(|_| PHONE_BLUETOOTH);
        let cell = self.cell.as_ref().filter(|_| self.phone_cell).map(PhoneCell::install);
        (wifi.into_iter().chain(bluetooth).chain(cell).collect(), bluetooth_source)
    }

    /// A capture ended: the phone's sources drop what they hear until the next starts.
    fn end_sources(&self) {
        if let Some(wifi) = &self.wifi {
            wifi.clear();
        }
        if let Some(bluetooth) = &self.bluetooth {
            bluetooth.clear();
        }
        if let Some(cell) = &self.cell {
            cell.clear();
        }
    }

    /// A fresh reader of the phone's health, for one watch or capture.
    fn health(&self) -> Option<HealthReader> {
        self.health.clone().map(|read| Box::new(move || read()) as HealthReader)
    }

    /// Stop any capture, committing its last batch, and close the link. A prepare still living is
    /// canceled, and waited for up to `upload::CANCEL_WAIT` so it deletes what it built; a send
    /// under way is not waited for.
    async fn shut_down(&mut self, done: &mut mpsc::UnboundedReceiver<Done>) {
        self.overlay.shut_down();
        let prepare_lives = self.batch.cancel_prepare();
        self.close().await;
        let was_running = self.running().is_some();
        self.at = At::NoBridge;
        // No capture starts now, so nothing wants the location for one (the module's `//!`).
        (self.phone_wifi, self.phone_bluetooth, self.phone_cell) = (false, false, false);
        if was_running {
            self.rebuild_cards();
        }
        if !prepare_lives {
            return;
        }
        let batch = &mut self.batch;
        let waited = tokio::time::timeout(upload::CANCEL_WAIT, async {
            while batch.prepare_lives() {
                let Some(job) = done.recv().await else { break };
                if let Done::Upload(report) = job {
                    // The cancel dropped any prepare waiting, so none is released.
                    let (_, _released) = batch.on_report(report);
                }
            }
        })
        .await;
        if waited.is_err() {
            tracing::warn!("the canceled upload's prepare did not end in time");
        }
    }
}

/// UPDATE.
impl Core {
    /// Download the images the offer needs, on the blocking pool, with the watch still running.
    fn download(&mut self) -> Option<Event> {
        let Some(Offer::Update(steps)) = self.offer() else {
            // `intent` refuses an Update with no offer to run; the flow moved on regardless.
            return Some(self.download_ended());
        };
        // With a device step the nodes step plans against the nodes heard after it (`update`'s
        // `//!`).
        let boards = match (&self.view, steps.device.is_some()) {
            (Some(view), false) => update::boards(&steps.nodes, &view.nodes),
            (Some(_), true) | (None, _) => update::every_board(),
        };
        let device = steps.device.is_some();
        self.update_outcome = None;
        self.download_seq += 1;
        let seq = self.download_seq;
        self.update = Some(UpdateTask::Downloading { seq });
        tracing::info!(tag = steps.tag, device, ?boards, "downloading the release");
        let (releases, cache, jobs) =
            (self.releases.clone(), self.firmware.clone(), self.jobs.clone());
        tokio::task::spawn_blocking(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                update::download(&releases, &steps.tag, &cache, device, &boards)
            }));
            let result = result.unwrap_or(Err(DownloadError::Panicked));
            let _ = jobs.send(Done::Downloaded { seq, result });
        });
        None
    }

    /// What a download that failed or was stopped leads to: back to the watch it never stopped, or
    /// to the problem it started from, with no link held.
    fn download_ended(&self) -> Event {
        match self.held {
            Held::Nothing => Event::UpdateLeftIncompatible,
            _ => Event::DownloadEnded,
        }
    }

    /// The download numbered `seq` ended: run the update on what it fetched, or say why not.
    async fn downloaded(&mut self, seq: u64, result: Result<Images, DownloadError>) {
        if !matches!(self.update, Some(UpdateTask::Downloading { seq: current }) if current == seq)
        {
            return;
        }
        match result {
            Ok(images) => {
                self.update = Some(UpdateTask::Downloaded { images });
                self.feed(Event::Downloaded).await;
            }
            Err(error) => {
                tracing::warn!(?error, "the download failed");
                let line = TextLine::new(update_words::download(&error, self.host), Tone::Fault);
                self.update_outcome = Some(UpdateOutcome::said(line));
                self.update = None;
                let ended = self.download_ended();
                self.feed(ended).await;
            }
        }
    }

    /// Hand the update's task its link, with the images downloaded: the watch's, stopped, or one
    /// opened to the incompatible device whose problem offered the update.
    async fn run_update(&mut self) -> Option<Event> {
        let Some(UpdateTask::Downloaded { images }) = self.update.take() else {
            return Some(self.download_ended());
        };
        let (link, bridge, reached) = match std::mem::take(&mut self.held) {
            Held::Watching { watch, .. } => match watch.stop().await {
                Ok(end) => (end.link, end.bridge, Reached::Announced),
                Err(error) => {
                    // The watch's task panicked and took the link with it, before anything was
                    // sent.
                    tracing::error!(%error, "stopping the watch for the update");
                    let closed = TextLine::new(update_words::CLOSED_NOTHING_SENT, Tone::Warning);
                    self.update_outcome = Some(UpdateOutcome::said(closed));
                    return Some(Event::UpdateEnded { link_back: false, ended: true });
                }
            },
            Held::Nothing => match self.reopen() {
                Ok(link) => (link, None, Reached::Opened),
                Err(why) => {
                    tracing::warn!(why, "the link to update the device did not open");
                    let line = TextLine::new(update_words::NOT_REACHED, Tone::Fault);
                    self.update_outcome = Some(UpdateOutcome::said(line));
                    return Some(Event::UpdateLeftIncompatible);
                }
            },
            other => {
                // Only a watch is held where a device is, and nothing with none.
                self.held = other;
                return Some(Event::DownloadEnded);
            }
        };
        let pin = match (self.link_pinned, &self.radio) {
            (false, Some(radio)) => {
                Some(Pin { radio: Arc::clone(radio), memory: self.settings.memory() })
            }
            (true, _) | (false, None) => None,
        };
        let over = link::link(self.over.unwrap_or(LinkOver::Simulated));
        let job = update::Job { link, over, bridge, reached, images, pin, host: self.host };
        let (stop, stopped) = watch::channel(false);
        let (said, progress) = watch::channel(update::downloading());
        let task = tokio::spawn(update::run(job, stopped, said));
        self.update = Some(UpdateTask::Running { stop, opened: reached == Reached::Opened });
        self.held = Held::Updating { task, progress };
        None
    }

    /// The link to the incompatible device kept from the last open, held to it (`link::reopen`).
    fn reopen(&mut self) -> Result<LinkHandle, String> {
        let Some((core, opening)) = self.incompatible.clone() else {
            return Err(wording::NOT_CONNECTED.to_owned());
        };
        let (radio, ports) = (self.radio.as_ref(), self.ports.as_ref());
        let link = link::reopen(&core, &opening, radio, ports, &self.simulator, &self.settings)?;
        let over = link::over(&opening);
        self.over = Some(over);
        self.settings = match over {
            LinkOver::Bluetooth => self.settings.clone().over(Link::Bluetooth),
            LinkOver::Usb => self.settings.clone().over(Link::Usb),
            LinkOver::Simulated => self.settings.clone().simulated(),
        };
        self.link_pinned = true;
        Ok(link)
    }

    /// Stop the download, which sends nothing, or ask the update's task to stop, unless its
    /// progress locks STOP: then say why.
    fn stop_update(&mut self) -> Option<Event> {
        match &self.update {
            Some(UpdateTask::Downloading { .. } | UpdateTask::Downloaded { .. }) => {
                let stopped = TextLine::new(update_words::STOPPED_NOTHING_SENT, Tone::Warning);
                self.update_outcome = Some(UpdateOutcome::said(stopped));
                self.update = None;
                Some(self.download_ended())
            }
            Some(UpdateTask::Running { stop, .. }) => {
                let lock = match &self.held {
                    Held::Updating { progress, .. } => progress.borrow().stop_lock.clone(),
                    _ => None,
                };
                match lock {
                    Some(lock) => self.say(TextLine::new(lock.text, Tone::Warning)),
                    None => {
                        stop.send_replace(true);
                    }
                }
                None
            }
            None => None,
        }
    }

    /// The update's task ended: hold the link it gave back, keep how it ended, and watch again, or
    /// return to the problem of a device it left incompatible.
    async fn updated(&mut self, ended: Result<Updated, JoinError>) {
        if !matches!(self.held, Held::Updating { .. }) {
            return;
        }
        let opened = matches!(self.update, Some(UpdateTask::Running { opened: true, .. }));
        self.held = Held::Nothing;
        self.update = None;
        let event = match ended {
            Ok(Updated { link: Some(link), bridge, pinned, incompatible, outcome }) => {
                tracing::info!(outcome = outcome.line.text, "the update ended");
                let ended = link.ended();
                self.update_outcome = Some(outcome);
                // The task says whether the link it gave back is held to one device: one it never
                // pinned, with no address to pin to, is pinned by the next UPDATE.
                self.link_pinned = pinned;
                let reached = bridge.is_some();
                self.held = Held::Linked { link, bridge };
                match incompatible {
                    Some(core) => {
                        let why = NotReady::Incompatible(core);
                        self.link_problem(Cause::NotReady(&why));
                        self.incompatible = self.opening.clone().map(|opening| (core, opening));
                        Event::UpdateLeftIncompatible
                    }
                    // A link opened to the problem that reached no device keeps the problem.
                    None if opened && !reached => Event::UpdateLeftIncompatible,
                    None => {
                        if opened {
                            self.incompatible = None;
                            self.unpaired = None;
                            self.clear_connect();
                        }
                        Event::UpdateEnded { link_back: true, ended }
                    }
                }
            }
            Ok(Updated { link: None, outcome, .. }) => {
                tracing::warn!(outcome = outcome.line.text, "the update ended with no link");
                self.update_outcome = Some(outcome);
                Event::UpdateEnded { link_back: true, ended: true }
            }
            Err(error) => {
                tracing::error!(%error, "the update's task");
                let line = TextLine::new(update_words::STOPPED_UNEXPECTEDLY, Tone::Fault);
                self.update_outcome = Some(UpdateOutcome::said(line));
                Event::UpdateEnded { link_back: false, ended: true }
            }
        };
        self.feed(event).await;
    }
}

/// The Settings tab.
impl Core {
    /// A fresh seed of the form: the device's view once it has announced itself, else the saved
    /// settings alone.
    fn seed(&self) -> Form {
        match settings::device(self.at.stage(), self.view.as_ref()) {
            Some(view) => Form::open(view, &self.settings),
            None => Form::offline(&self.settings),
        }
    }

    /// Follow the device with the form (the module's `//!`), saying when a staged row or the
    /// format confirm is dropped.
    fn follow_form(&mut self) {
        let shown = settings::device(self.at.stage(), self.view.as_ref());
        let live = shown.is_some();
        let rate_shown = !settings::hidden(Row::GpsRate, shown);
        let device = match (self.form_live, live) {
            (false, true) => Some(settings::Device::Arrived),
            (true, false) => Some(settings::Device::Went),
            (false, false) | (true, true) => None,
        };
        self.form_live = live;
        if let Some(notice) = self.tab.follow(self.seed(), device, rate_shown, Instant::now()) {
            self.say(notice);
        }
    }

    /// Take one of the Settings tab's intents.
    fn settings_intent(&mut self, intent: SettingsIntent) {
        let device = settings::device(self.at.stage(), self.view.as_ref());
        match intent {
            SettingsIntent::Step { row, delta } => match settings::group(row) {
                settings::Group::Bridge => {
                    self.tab.step(row, delta, device, self.at == At::Updating);
                }
                settings::Group::Phone => {
                    // The device a link announced, remembered when remember turns on.
                    let connected = self.device.as_ref().map(|core| core.mac);
                    if let Some(line) =
                        self.tab.save_phone_row(row, delta, &self.settings, connected)
                    {
                        self.say(line);
                    }
                }
            },
            SettingsIntent::SetKey { key, text } => {
                let failed = self.tab.save_key(&self.settings, key, &text);
                // The Captures cards follow the keys.
                self.reread_keys();
                if let Some(line) = failed {
                    self.say(line);
                }
            }
            SettingsIntent::AddExcluded(ssid) => self.edit_excluded(ListEdit::Add(ssid)),
            SettingsIntent::RemoveExcluded(ssid) => self.edit_excluded(ListEdit::Remove(ssid)),
            SettingsIntent::SetUnits(units) => self.tab.set_units(units),
            SettingsIntent::SetPhoneWifi(on) => self.phone_wifi = on,
            SettingsIntent::SetPhoneBluetooth(on) => self.phone_bluetooth = on,
            SettingsIntent::SetPhoneCell(on) => self.phone_cell = on,
            SettingsIntent::Apply => self.apply_settings(),
            SettingsIntent::Discard => {
                let seed = self.seed();
                self.tab.discard(seed);
            }
            SettingsIntent::FormatSd => {
                if let Some(card_mb) = settings::can_format(device, self.controls_live()) {
                    let ticket = self.next_ticket();
                    self.tab.ask_format(ticket, card_mb);
                }
            }
            SettingsIntent::ConfirmFormatSd { ticket } => self.confirm_format(ticket),
            SettingsIntent::CancelFormatSd => {
                if self.tab.cancel_format() {
                    self.say(TextLine::new(settings_words::NOT_FORMATTED, Tone::Hint));
                }
            }
            SettingsIntent::StartNewExcluded => {
                if self.settings.excluded_unreadable() {
                    let ticket = self.next_ticket();
                    self.tab.ask_new_excluded(ticket);
                }
            }
            SettingsIntent::ConfirmNewExcluded { ticket } => self.start_new_excluded(ticket),
            SettingsIntent::CancelNewExcluded => self.tab.cancel_new_excluded(),
        }
    }

    /// The operator's yes to the new excluded list's confirm showing `ticket`. No engine is told:
    /// one that runs holds an empty list already. The Scan tab's locks and the Settings tab's read
    /// the settings in every model; the cards are built ahead, so they are built again.
    fn start_new_excluded(&mut self, ticket: u64) {
        if !self.tab.take_new_excluded(ticket) {
            tracing::debug!(ticket, "no new excluded list asked for under that ticket");
            return;
        }
        match self.settings.start_new_excluded() {
            Ok(_) => self.rebuild_cards(),
            Err(error) => {
                tracing::warn!(%error, "new excluded list not saved");
                self.refuse(settings_words::NEW_EXCLUDED_NOT_SAVED);
            }
        }
    }

    /// Put what is staged in force: through the watch's or the capture's controls, or saved with
    /// no device. Between the two, and while the device's link is down, nothing takes it and it
    /// stays staged (`crate::settings` `//!`).
    fn apply_settings(&mut self) {
        let live =
            self.commanded().map(|(controls, snapshots)| (controls, snapshots.borrow().clone()));
        let applying = match live {
            // A device's link is down. A capture with no device has no `over`, and its link never
            // reads as up.
            Some((_, snapshot)) if self.over.is_some() && !snapshot.link_up => {
                self.tab.clear_refusal();
                Applying::Staged(TextLine::new(settings_words::NOT_APPLIED, Tone::Warning))
            }
            Some((controls, snapshot)) => self.tab.apply_live(&controls, &snapshot, Instant::now()),
            None => {
                self.tab.clear_refusal();
                match self.at.stage() {
                    Stage::NoBridge | Stage::Connecting => self.tab.apply_offline(&self.settings),
                    // After a capture with no device, nothing holds a device either.
                    Stage::Summary if self.at.unlinked() => self.tab.apply_offline(&self.settings),
                    Stage::Stopping => {
                        Applying::Staged(TextLine::new(wording::SCAN_STOPPING, Tone::Warning))
                    }
                    Stage::Updating => {
                        Applying::Staged(TextLine::new(update_words::STOP_IT_FIRST, Tone::Warning))
                    }
                    Stage::Idle | Stage::WaitingForFix | Stage::Scanning | Stage::Summary => {
                        Applying::Staged(TextLine::new(wording::ENGINE_BUSY, Tone::Warning))
                    }
                }
            }
        };
        match applying {
            Applying::Done(line) | Applying::Staged(line) => self.say(line),
        }
    }

    /// Make `edit` to the excluded list and put the list in force at once, where Apply would put
    /// what is staged: through the watch's or the capture's controls, or saved with no device.
    /// Between the two, nothing takes it and the list stays as it was, as it does while the stored
    /// list could not be read.
    fn edit_excluded(&mut self, edit: ListEdit) {
        if let Some(lock) = settings::excluded_lock(&self.settings) {
            self.say(lock);
            return;
        }
        let controls = self.controls();
        let put = match &controls {
            Some(controls) => Put::Live(controls),
            None => match self.at.stage() {
                Stage::NoBridge | Stage::Connecting => Put::Offline(&self.settings),
                Stage::Summary if self.at.unlinked() => Put::Offline(&self.settings),
                Stage::Stopping => {
                    Put::Refused(TextLine::new(wording::SCAN_STOPPING, Tone::Warning))
                }
                Stage::Updating => {
                    Put::Refused(TextLine::new(update_words::STOP_IT_FIRST, Tone::Warning))
                }
                Stage::Idle | Stage::WaitingForFix | Stage::Scanning | Stage::Summary => {
                    Put::Refused(TextLine::new(wording::ENGINE_BUSY, Tone::Warning))
                }
            },
        };
        if let Some(line) = self.tab.edit_excluded(edit, put, Instant::now()) {
            self.say(line);
        }
    }

    /// The operator's yes to the format confirm showing `ticket`: sent only while it is the one
    /// shown, the link is up and a watch or a capture takes commands, as the terminal checks again
    /// at its yes.
    fn confirm_format(&mut self, ticket: u64) {
        if !self.tab.take_format(ticket) {
            self.say(TextLine::new(settings_words::FORMAT_STALE, Tone::Warning));
            return;
        }
        let up = self.view.as_ref().is_some_and(|view| view.link.up);
        let said = match self.controls() {
            _ if !up => TextLine::new(settings_words::SD_NOT_CONNECTED, Tone::Warning),
            Some(controls) => match controls.command(Command::FormatSd) {
                Ok(()) => TextLine::new(settings_words::FORMATTING, Tone::Hint),
                Err(_) => TextLine::new(wording::ENGINE_BUSY, Tone::Warning),
            },
            None if self.at.stage() == Stage::Stopping => {
                TextLine::new(wording::SCAN_STOPPING, Tone::Warning)
            }
            None if self.at.stage() == Stage::Updating => {
                TextLine::new(update_words::STOP_IT_FIRST, Tone::Warning)
            }
            None => TextLine::new(wording::ENGINE_BUSY, Tone::Warning),
        };
        self.say(said);
    }
}

/// The Map tab.
impl Core {
    /// Take one of the Map tab's intents.
    fn map_intent(&mut self, intent: MapIntent) {
        match intent {
            MapIntent::Visible(visible) => {
                if visible && !self.map.visible {
                    self.map.shows = self.map.shows.wrapping_add(1);
                }
                self.map.visible = visible;
                if visible {
                    self.check_map_shown();
                }
                self.send_follow();
                let ask = self.overlay.visible(visible, Instant::now());
                self.spawn_territory(ask);
            }
            MapIntent::KeepShown(shown) => self.map.keep_shown = shown,
            MapIntent::Show { capture: None } => self.pick_map(),
            MapIntent::Show { capture: Some(name) } => {
                if let Some(row) = self.row(&name) {
                    self.set_map(Some(row.path));
                }
            }
            MapIntent::Territories(prefs) => {
                let ask = self.overlay.prefs(prefs, Instant::now());
                self.spawn_territory(ask);
            }
            MapIntent::Camera(camera) => self.overlay.camera(camera, Instant::now()),
            MapIntent::CancelTerritories => self.overlay.cancel(Instant::now()),
            MapIntent::Tap(point) => {
                let pick = self.overlay.tap(point.lat, point.lon);
                self.spawn_pick(pick);
            }
            MapIntent::KeepOffline(radius) => {
                let here = self.here().map(|here| (here.lat, here.lon));
                let distance = self.tab.units().distance;
                let job = self.overlay.keep(radius, here, distance, Instant::now());
                self.spawn_territory(job);
            }
            MapIntent::CancelKeepOffline => self.overlay.cancel_keep(),
            MapIntent::Streets(on) => self.streets.switch(on),
            MapIntent::KeepStreets(radius) => {
                let here = self.here().map(|here| (here.lat, here.lon));
                let distance = self.tab.units().distance;
                let now = (Instant::now(), Timestamp::now().as_second());
                self.streets.keep(radius, here, distance, now);
            }
            MapIntent::CancelKeepStreets => self.streets.cancel(),
            MapIntent::StreetsKeepShown(shown) => self.map.streets_keep_shown = shown,
            MapIntent::StreetsProgress { id, tiles, bytes } => {
                self.streets.progress(id, tiles, bytes);
            }
            MapIntent::StreetsEnded { id, end } => self.streets.ended(id, end),
            MapIntent::StreetsHeld(held) => self.streets.held(held),
        }
    }

    /// Read what the territory cache holds, on the blocking pool, so the model words it before any
    /// fetch.
    fn read_stored(&self) {
        let (path, jobs) = (self.territories.clone(), self.jobs.clone());
        tokio::task::spawn_blocking(move || {
            let stored = catch_unwind(AssertUnwindSafe(|| territory::read_stored(&path)));
            let stored = stored.unwrap_or_else(|_| {
                tracing::error!("reading what the territory cache holds panicked");
                None
            });
            let _ = jobs.send(Done::TerritoryStored(stored));
        });
    }

    /// Read `pick`'s cell, if any, on the blocking pool, reporting on the job channel.
    fn spawn_pick(&self, pick: Option<Pick>) {
        let Some(pick) = pick else { return };
        let (path, jobs) = (self.territories.clone(), self.jobs.clone());
        tokio::task::spawn_blocking(move || {
            let held =
                catch_unwind(AssertUnwindSafe(|| territory::pick(&path, pick.lat, pick.lon)));
            let _ = jobs.send(Done::Picked(pick, held.map_err(|_| Unwound)));
        });
    }

    /// Read what is stored in view, on the blocking pool, when the overlay asks for it, reporting
    /// on the job channel.
    fn look_at_view(&mut self) {
        let Some(look) = self.overlay.look(Instant::now()) else { return };
        let (path, jobs) = (self.territories.clone(), self.jobs.clone());
        tokio::task::spawn_blocking(move || {
            let read = catch_unwind(AssertUnwindSafe(|| territory::read_view(&path, &look)));
            let _ = jobs.send(Done::Looked(look, read.map_err(|_| Unwound)));
        });
    }

    /// Start the territory job the overlay's plan is due for.
    fn territory_due(&mut self) {
        let ask = self.overlay.due(Instant::now());
        self.spawn_territory(ask);
    }

    /// Run `job`, if any, on the blocking pool, reporting on the job channel.
    fn spawn_territory(&self, job: Option<territory::Job>) {
        let client = Client::new(&self.wdgwars, self.wdgwars_key.clone());
        let (path, jobs) = (self.territories.clone(), self.jobs.clone());
        let ask = match job {
            None => return,
            Some(territory::Job::View(ask)) => ask,
            Some(territory::Job::Keep(ask)) => {
                tokio::task::spawn_blocking(move || {
                    let planned = |of| {
                        let _ = jobs.send(Done::KeepPlanned(of));
                    };
                    let committed = || {
                        let _ = jobs.send(Done::KeepCommitted);
                    };
                    let clock = || Timestamp::now().as_second();
                    let report = catch_unwind(AssertUnwindSafe(|| {
                        territory::keep(&path, &client, &ask, clock, planned, committed)
                    }));
                    let _ = jobs.send(Done::Keep(report.map_err(|_| Unwound)));
                });
                return;
            }
        };
        tokio::task::spawn_blocking(move || {
            let fetching = || {
                let _ = jobs.send(Done::TerritoryFetching);
            };
            let now = Timestamp::now().as_second();
            let report = catch_unwind(AssertUnwindSafe(|| {
                territory::fetch(&path, &client, &ask, now, fetching)
            }));
            let _ = jobs.send(Done::Territory(report.map_err(|_| Unwound)));
        });
    }

    /// Whether the capture shown is the one running.
    fn map_live(&self) -> bool {
        self.map.shown.is_some() && self.running() == self.map.shown.as_deref()
    }

    /// Show the default: the capture running, or none.
    fn pick_map(&mut self) {
        self.set_map(self.running().map(Path::to_path_buf));
    }

    /// Show `shown`, moving the epoch when it is another capture.
    fn set_map(&mut self, shown: Option<PathBuf>) {
        if shown != self.map.shown {
            self.map.epoch = self.map.epoch.checked_add(1).unwrap_or(map::FIRST_EPOCH);
            self.map.shown = shown;
            self.map.read = None;
        }
        self.send_follow();
    }

    /// Return the map to the default when the capture shown is no longer in the directory.
    fn check_map_shown(&mut self) {
        if self.map.shown.as_deref().is_some_and(|shown| !shown.exists()) {
            tracing::info!("the capture on the map is gone");
            self.pick_map();
        }
    }

    /// Tell the follower what to read now.
    fn send_follow(&self) {
        let follow = Follow {
            epoch: self.map.epoch,
            capture: self.map.shown.clone(),
            live: self.map_live(),
            visible: self.map.visible,
            shows: self.map.shows,
        };
        self.map.follow.send_if_modified(|asked| {
            let changed = *asked != follow;
            *asked = follow;
            changed
        });
    }
}

/// The Captures tab.
impl Core {
    /// Take one of the Captures tab's intents.
    async fn captures_intent(&mut self, intent: CapturesIntent) {
        match intent {
            CapturesIntent::Refresh => {
                self.reread_keys();
                self.check_map_shown();
                self.refresh();
            }
            CapturesIntent::Delete { what } => self.delete(what),
            CapturesIntent::ConfirmDelete { ticket } => self.confirm_delete(ticket).await,
            CapturesIntent::CancelDelete => {
                if matches!(self.job, Some(Job::Deleting { .. })) {
                    self.job = None;
                }
            }
            CapturesIntent::PrepareUpload { which } => self.prepare_upload(which),
            CapturesIntent::ConfirmUpload { ticket } => match self.batch.confirm(ticket) {
                Ok(job) => self.spawn_send(job),
                Err(batch::Stale) => tracing::debug!(ticket, "a stale upload ticket"),
            },
            CapturesIntent::CancelUpload => self.batch.cancel(),
            CapturesIntent::StopUpload => self.batch.stop(),
            CapturesIntent::PrepareShare { capture, what, to } => self.share(&capture, what, to),
            CapturesIntent::DismissJob => {
                if self.busy().is_none() {
                    self.job = None;
                }
            }
        }
    }

    /// Take a job's report.
    async fn done(&mut self, done: Done) {
        match done {
            Done::Downloaded { seq, result } => self.downloaded(seq, result).await,
            Done::TerritoryFetching => self.overlay.fetching(),
            Done::Territory(report) => {
                let report = report.unwrap_or_else(|Unwound| {
                    tracing::error!("the territory fetch panicked");
                    let outcome = territory::Outcome::Stopped;
                    territory::Report { view: None, outcome, stored: None }
                });
                let job = self.overlay.reported(report, Instant::now());
                self.spawn_territory(job);
                let pick = self.overlay.repick();
                self.spawn_pick(pick);
            }
            Done::KeepPlanned(of) => self.overlay.keep_planned(of),
            Done::KeepCommitted => {
                let pick = self.overlay.keep_committed();
                self.spawn_pick(pick);
            }
            Done::Keep(report) => {
                let report = report.unwrap_or_else(|Unwound| {
                    tracing::error!("keeping territories for offline use panicked");
                    territory::KeepReport { outcome: territory::KeepOutcome::Stopped, stored: None }
                });
                let job = self.overlay.keep_reported(report, Instant::now());
                self.spawn_territory(job);
                let pick = self.overlay.repick();
                self.spawn_pick(pick);
            }
            Done::TerritoryStored(stored) => {
                if let Some(stored) = stored {
                    self.overlay.stored_read(stored);
                }
            }
            Done::SetUp(listed) => {
                if self.rests() {
                    tracing::info!(listed = listed.len(), "the devices set up");
                    self.list(&listed);
                }
            }
            Done::Picked(pick, held) => {
                let held = held.unwrap_or_else(|Unwound| {
                    tracing::error!("reading the tapped territory cell panicked");
                    None
                });
                let again = self.overlay.picked(pick, held);
                self.spawn_pick(again);
            }
            Done::Looked(look, summary) => {
                // Read as nothing stored, a view whose read panics is not asked for again.
                let summary = summary.unwrap_or_else(|Unwound| {
                    tracing::error!("reading what is stored in the map's view panicked");
                    ViewSummary::NOTHING_STORED
                });
                self.overlay.looked(look, summary);
            }
            Done::Trail(report) => {
                if report.epoch == self.map.epoch {
                    self.map.read = Some(report.outcome);
                }
            }
            Done::Rows { seq, rows } => {
                if seq != self.rows_seq {
                    return;
                }
                self.loaded = true;
                match rows {
                    Ok(Ok(rows)) => {
                        self.rows = rows;
                        self.rows_error = None;
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(%error, dir = %self.captures.display(), "reading the captures");
                        self.rows.clear();
                        self.rows_error = Some(TextLine::new(words::NOT_READ, Tone::Fault));
                    }
                    Err(Unwound) => {
                        tracing::error!(dir = %self.captures.display(), "reading the captures panicked");
                        self.rows.clear();
                        self.rows_error = Some(TextLine::new(words::READ_STOPPED, Tone::Fault));
                    }
                }
                let keys = self.settings.saved().api_keys;
                self.involved = upload::involved(&keys);
                self.rebuild_cards();
            }
            Done::Upload(report) => {
                let (reported, released) = self.batch.on_report(report);
                if let Some(job) = released {
                    self.spawn_prepare(job);
                }
                if let Reported::Finished { failed, unsent } = reported {
                    tracing::info!(failed = failed.len(), unsent = unsent.len(), "upload ended");
                    // With its sheet down, the end is a notice (`captures`' `//!`).
                    if !matches!(self.job, Some(Job::Upload)) {
                        self.say(words::upload_ended(&failed, &unsent));
                    }
                    self.refresh();
                }
            }
            Done::Shared { capture, to, result } => {
                let job = match result {
                    Ok(Ok(Shared { paths, mime, unfolded })) => {
                        tracing::info!(capture, files = paths.len(), mime, "share ready");
                        if unfolded {
                            self.say(TextLine::new(words::NOT_FOLDED, Tone::Warning));
                        }
                        let paths = paths.into_iter().map(absolute).collect();
                        let ticket = self.next_ticket();
                        JobModel::ShareReady { ticket, to, paths, mime: mime.to_owned() }
                    }
                    // `shared` logged why.
                    Ok(Err(line)) => JobModel::Failed { line },
                    Err(Unwound) => {
                        tracing::error!(capture, "the share panicked");
                        JobModel::Failed { line: TextLine::new(words::SHARE_STOPPED, Tone::Fault) }
                    }
                };
                self.job = Some(Job::Shown(job));
                self.refresh();
            }
        }
    }

    /// Remove the upload directories a killed upload left, before any upload starts, and the old
    /// shares' CSVs.
    async fn remove_leftovers(&self) {
        let temp = self.temp.clone();
        let swept = tokio::task::spawn_blocking(move || {
            shares::sweep(&temp, SystemTime::now());
            upload::remove_leftovers(&temp)
        });
        match swept.await {
            Ok(leftovers) => {
                for (path, error) in &leftovers.failures {
                    tracing::warn!(path = %path.display(), %error, "removing a leftover upload");
                }
                tracing::info!(
                    removed = leftovers.removed,
                    skipped = leftovers.skipped,
                    "leftover uploads"
                );
            }
            Err(error) => tracing::error!(%error, "removing leftover uploads and shares"),
        }
    }

    /// Read the captures again, on the blocking pool. Only the latest read's rows are kept.
    fn refresh(&mut self) {
        self.rows_seq += 1;
        let seq = self.rows_seq;
        let dir = self.captures.clone();
        let jobs = self.jobs.clone();
        tokio::task::spawn_blocking(move || {
            let rows = catch_unwind(AssertUnwindSafe(|| capture::rows(&dir)));
            let _ = jobs.send(Done::Rows { seq, rows: rows.map_err(|_| Unwound) });
        });
    }

    /// Why an intent on every capture is refused now: the first read has not ended, or the last
    /// failed.
    fn list_unread(&self) -> Option<&'static str> {
        if !self.loaded {
            Some(words::STILL_READING)
        } else if self.rows_error.is_some() {
            Some(words::NOT_READ)
        } else {
            None
        }
    }

    /// The capture running, while one runs.
    fn running(&self) -> Option<&Path> {
        match self.at {
            At::WaitingForFix(_) | At::Scanning(_) | At::Stopping(_) => self.capture.as_deref(),
            At::NoBridge | At::Connecting | At::Idle | At::Summary(_) | At::Updating => None,
        }
    }

    /// Every capture last read but the one running.
    fn ended_captures(&self) -> Vec<PathBuf> {
        let running = self.running();
        let paths = self.rows.iter().map(|row| &row.path);
        paths.filter(|path| Some(path.as_path()) != running).cloned().collect()
    }

    /// What `row` allows now.
    fn allowed(&self, row: &CaptureRow) -> captures::Allowed {
        let running = self.running() == Some(row.path.as_path());
        captures::allowed(row, running, self.settings.excluded_unreadable())
    }

    /// The row last read named `name`, or `None`, logged, when no row is.
    fn row(&self, name: &str) -> Option<CaptureRow> {
        let row = self.rows.iter().find(|row| row.path.file_name().is_some_and(|own| own == name));
        if row.is_none() {
            tracing::debug!(name, "no capture by that name");
        }
        row.cloned()
    }

    /// What holds the slot, as its busy notice, or `None` when nothing under way does.
    fn busy(&self) -> Option<&'static str> {
        if self.batch.under_way() {
            return Some(words::UPLOAD_RUNNING);
        }
        match self.job.as_ref()? {
            Job::Shown(JobModel::SharePreparing { .. }) => Some(words::SHARE_PREPARING),
            Job::Deleting { .. } => Some(words::DELETE_WAITING),
            Job::Shown(_) | Job::Upload => None,
        }
    }

    /// Why a delete is refused now: an upload is under way, or a canceled prepare still reads its
    /// captures.
    fn delete_refused(&self) -> Option<&'static str> {
        if self.batch.under_way() {
            Some(words::UPLOAD_RUNNING)
        } else if self.batch.prepare_lives() {
            Some(words::UPLOAD_STOPPING)
        } else {
            None
        }
    }

    /// Tell the operator why an intent was refused.
    fn refuse(&mut self, why: &str) {
        self.say(TextLine::new(why, Tone::Warning));
    }

    /// A fresh delete or share ticket.
    fn next_ticket(&mut self) -> u64 {
        self.ticket += 1;
        self.ticket
    }

    /// Ask to delete `what`: resolve it from the rows last read, and show its confirm.
    fn delete(&mut self, what: DeleteWhat) {
        // The capture named, or `None` for every one.
        let row = match &what {
            DeleteWhat::Capture(name) => {
                let Some(row) = self.row(name) else { return };
                Some(row)
            }
            DeleteWhat::Everything => {
                if let Some(why) = self.list_unread() {
                    self.refuse(why);
                    return;
                }
                None
            }
        };
        if let Some(why) = self.delete_refused().or_else(|| self.busy()) {
            self.refuse(why);
            return;
        }
        let (captures, line) = match row {
            Some(row) => {
                if let Some(why) = self.allowed(&row).delete {
                    self.refuse(&why.text);
                    return;
                }
                (vec![row.path], words::DELETE_CAPTURE.to_owned())
            }
            None => {
                let captures = self.ended_captures();
                if captures.is_empty() {
                    self.refuse(words::NOTHING_TO_DELETE);
                    return;
                }
                let line = words::delete_everything(captures.len(), self.running().is_some());
                (captures, line)
            }
        };
        let ticket = self.next_ticket();
        let line = TextLine::new(line, Tone::Warning);
        self.job = Some(Job::Deleting { ticket, line, captures });
        self.reread_keys();
    }

    /// The operator's yes to the delete confirm showing `ticket`: delete, and say what went. A
    /// ticket that is not the confirm's deletes nothing.
    async fn confirm_delete(&mut self, ticket: u64) {
        if let Some(why) = self.delete_refused() {
            self.refuse(why);
            return;
        }
        if !matches!(self.job, Some(Job::Deleting { ticket: shown, .. }) if shown == ticket) {
            tracing::debug!(ticket, "a stale delete ticket");
            return;
        }
        let Some(Job::Deleting { captures, .. }) = self.job.take() else { return };
        let dir = self.captures.clone();
        let deleted =
            tokio::task::spawn_blocking(move || capture::delete(&dir, &captures, &Exports::None))
                .await;
        let job = match deleted {
            Ok(deleted) => {
                for (path, error) in &deleted.failures {
                    tracing::warn!(path = %path.display(), %error, "deleting");
                }
                let tone = if deleted.failures.is_empty() { Tone::Ok } else { Tone::Warning };
                JobModel::Deleted { line: TextLine::new(words::deleted(&deleted), tone) }
            }
            Err(error) => {
                tracing::error!(%error, "the delete panicked");
                JobModel::Failed { line: TextLine::new(words::DELETE_STOPPED, Tone::Fault) }
            }
        };
        self.job = Some(Job::Shown(job));
        self.check_map_shown();
        self.refresh();
    }

    /// Prepare an upload of `which`, with the keys and excluded SSIDs saved now. The capture
    /// running is refused, and "all new" leaves it out. Both are refused while the excluded list
    /// could not be read, which the batch cannot know: it would send what the operator excluded.
    /// The other upload locks are not checked: the batch refuses the same captures and words why.
    fn prepare_upload(&mut self, which: UploadWhich) {
        let list_lost = self.settings.excluded_unreadable();
        let (captures, all_new) = match which {
            UploadWhich::One(name) => {
                let Some(row) = self.row(&name) else { return };
                if self.running() == Some(row.path.as_path()) {
                    self.refuse(words::CAPTURE_RUNNING);
                    return;
                }
                if list_lost && let Some(why) = self.allowed(&row).upload {
                    self.refuse(&why.text);
                    return;
                }
                (vec![row.path], false)
            }
            UploadWhich::AllNew => {
                if list_lost {
                    self.refuse(settings_words::EXCLUDED_UNREADABLE);
                    return;
                }
                if let Some(why) = self.list_unread() {
                    self.refuse(why);
                    return;
                }
                let captures = self.ended_captures();
                if captures.is_empty() && self.running().is_some() {
                    self.refuse(words::CAPTURE_RUNNING);
                    return;
                }
                // Test data goes too, so the confirm notes it.
                (captures, true)
            }
        };
        if let Some(busy) = self.busy() {
            self.refuse(busy);
            return;
        }
        if let Err(error) = std::fs::create_dir_all(&self.temp) {
            tracing::warn!(dir = %self.temp.display(), %error, "creating the upload's folder");
            let line = TextLine::new(wording::UPLOAD_FOLDER_NOT_CREATED, Tone::Fault);
            self.job = Some(Job::Shown(JobModel::Failed { line }));
            return;
        }
        let saved = self.settings.saved();
        self.note_keys(&saved.api_keys);
        self.upload_captures = u32::try_from(captures.len()).unwrap_or(u32::MAX);
        let request = batch::Request {
            captures,
            keys: saved.api_keys,
            excluded_ssids: saved.excluded_ssids,
            all_new,
            parts_dir: self.temp.clone(),
            version: self.version.clone(),
        };
        self.job = Some(Job::Upload);
        if let Some(job) = self.batch.start(request) {
            self.spawn_prepare(job);
        }
    }

    /// Run an upload's prepare on the blocking pool, reporting on the job channel.
    fn spawn_prepare(&self, job: PrepareJob) {
        let (jobs, before) = (self.jobs.clone(), self.before_prepare.clone());
        tokio::task::spawn_blocking(move || {
            if let Some(before) = before {
                before();
            }
            job.run(|report| {
                let _ = jobs.send(Done::Upload(report));
            });
        });
    }

    /// Run an upload's send on the blocking pool, reporting on the job channel.
    fn spawn_send(&self, job: SendJob) {
        let jobs = self.jobs.clone();
        tokio::task::spawn_blocking(move || {
            job.run(|report| {
                let _ = jobs.send(Done::Upload(report));
            });
        });
    }

    /// Ready the capture `name`'s `what` for `to`, on the blocking pool.
    fn share(&mut self, name: &str, what: ShareWhat, to: ShareTo) {
        let Some(row) = self.row(name) else { return };
        if let Some(busy) = self.busy() {
            self.refuse(busy);
            return;
        }
        let can = self.allowed(&row);
        let locked = match what {
            ShareWhat::Database => can.share_database,
            ShareWhat::Export => can.share_export,
        };
        if let Some(why) = locked {
            self.refuse(&why.text);
            return;
        }
        self.job = Some(Job::Shown(JobModel::SharePreparing { capture: name.to_owned() }));
        let saved = self.settings.saved();
        self.note_keys(&saved.api_keys);
        let excluded = saved.excluded_ssids;
        let (temp, version) = (self.temp.clone(), self.version.clone());
        let (jobs, capture) = (self.jobs.clone(), name.to_owned());
        tokio::task::spawn_blocking(move || {
            let result =
                catch_unwind(AssertUnwindSafe(|| shared(&row, what, &temp, &excluded, &version)));
            let _ = jobs.send(Done::Shared { capture, to, result: result.map_err(|_| Unwound) });
        });
    }
}

/// The files a share of `row`'s `what` carries. A database's WAL is folded in first, and goes
/// beside it when it cannot be; with no WAL, the `.db` goes alone. A CSV is built under `temp`
/// every time (`shares`).
fn shared(
    row: &CaptureRow,
    what: ShareWhat,
    temp: &Path,
    excluded: &[String],
    version: &str,
) -> Result<Shared, TextLine> {
    match what {
        ShareWhat::Database => match store::fold_wal(&row.path) {
            Ok(()) => {
                Ok(Shared { paths: vec![row.path.clone()], mime: MIME_DATABASE, unfolded: false })
            }
            Err(error) => {
                tracing::warn!(db = %row.path.display(), %error, "folding the WAL in");
                let wal = wal_of(&row.path);
                if wal.exists() {
                    let paths = vec![row.path.clone(), wal];
                    Ok(Shared { paths, mime: MIME_DATABASE_AND_WAL, unfolded: true })
                } else {
                    let paths = vec![row.path.clone()];
                    Ok(Shared { paths, mime: MIME_DATABASE, unfolded: false })
                }
            }
        },
        ShareWhat::Export => {
            match shares::build_csv(&row.path, temp, excluded, version, SystemTime::now()) {
                Ok(done) => {
                    let (rows, files) = (done.summary.rows, done.files.len());
                    tracing::info!(rows, files, "built a share's CSV");
                    Ok(Shared { paths: done.files, mime: MIME_EXPORT, unfolded: false })
                }
                Err(error) => {
                    let chain = words::chain(&error);
                    tracing::warn!(db = %row.path.display(), error = chain, "building a share's CSV");
                    Err(TextLine::new(words::export_failed(&error), Tone::Fault))
                }
            }
        }
    }
}

/// Log what a stopped capture wrote, and why when it ended itself, which the Summary shows too
/// when the capture leads to one.
fn log_stop(end: &SessionEnd) {
    let (written, lost) = (end.report.written, end.report.lost());
    tracing::info!(written, lost, "capture stopped");
    if let Some(reason) = end.reason {
        tracing::warn!("{}", wording::capture_stopped(reason));
    }
}

/// The WAL beside the capture `db`.
fn wal_of(db: &Path) -> PathBuf {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    PathBuf::from(wal)
}

/// `path` made absolute, as the phone's file provider takes it.
fn absolute(path: PathBuf) -> String {
    std::path::absolute(&path).unwrap_or(path).to_string_lossy().into_owned()
}
